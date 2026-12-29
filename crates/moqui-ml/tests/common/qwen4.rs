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

//! A tiny Qwen4 as a GGUF's two shards, on made-up weights: three layers (two linear, the second with the n-gram
//! embedding, and one of full attention whose indexer picks from about 20 tokens on) and the multi-token prediction
//! block, a byte-level tokenizer and a chat template that takes images; and its vision tower of one block. Its answers mean nothing and are always the
//! same, and any token or image before them changes them.

use std::path::Path;

use candle_core::quantized::gguf_file::{self, Value as G};
use candle_core::quantized::{GgmlDType, QTensor};

/// The decoder's width.
pub const D: usize = 32;
/// The image token, one past the bytes and the chat's own.
pub const IMAGE: u32 = 260;
const VOCAB: usize = 263;
const HC: usize = 2;
const LOW_RANK: usize = 8;

pub const FILES: [&str; 2] = ["tiny-00001-of-00002.gguf", "tiny-00002-of-00002.gguf"];
pub const TOWER: &str = "mmproj-F32.gguf";

const TEMPLATE: &str = "{%- for m in messages -%}<|im_start|>{{ m.role }}\n{% if m.content is string %}{{ m.content }}\
{% else %}{% for p in m.content %}{% if p.type == 'image' %}<|vision_start|><|image_pad|><|vision_end|>{% else %}\
{{ p.text }}{% endif %}{% endfor %}{% endif %}<|im_end|>\n{% endfor %}\
{% if add_generation_prompt %}<|im_start|>assistant\n{% endif %}";

/// `n` values in [-1, 1), the same for the same `name`.
pub fn values(name: &str, n: usize) -> Vec<f32> {
    let mut x = name.bytes().fold(0xcbf2_9ce4_8422_2325u64, |h, b| {
        (h ^ b as u64).wrapping_mul(0x100_0000_01b3)
    });
    (0..n)
        .map(|_| {
            x ^= x << 13;
            x ^= x >> 7;
            x ^= x << 17;
            (x >> 40) as f32 / (1u64 << 23) as f32 - 1.0
        })
        .collect()
}

pub fn tensor(name: &str, dims: &[usize], dtype: GgmlDType) -> (String, QTensor) {
    let mut v = values(name, dims.iter().product());
    for x in &mut v {
        *x = match name {
            n if n.contains("norm") => 1.0 + *x * 0.3,
            n if n.ends_with("ssm_a") => -0.5 + *x * 0.3,
            n if n.contains("token_embd") => *x,
            _ => *x * 0.5,
        };
    }
    let t = candle_core::Tensor::from_vec(v, dims, &candle_core::Device::Cpu).unwrap();
    (name.to_string(), QTensor::quantize(&t, dtype).unwrap())
}

/// GPT-2's printable stand-in for each byte, which a `gpt2` vocabulary is written in.
fn byte_tokens() -> Vec<String> {
    let printable = |b: u32| (33..=126).contains(&b) || (161..=172).contains(&b) || (174..=255).contains(&b);
    let mut next = 256;
    (0..256u32)
        .map(|b| {
            let c = if printable(b) {
                b
            } else {
                next += 1;
                next - 1
            };
            char::from_u32(c).unwrap().to_string()
        })
        .collect()
}

pub fn write(path: &Path, meta: &[(String, G)], tensors: &[(String, QTensor)]) {
    let meta: Vec<(&str, &G)> = meta.iter().map(|(k, v)| (k.as_str(), v)).collect();
    let tensors: Vec<(&str, &QTensor)> = tensors.iter().map(|(k, v)| (k.as_str(), v)).collect();
    gguf_file::write(&mut std::fs::File::create(path).unwrap(), &meta, &tensors).unwrap();
}

/// The metadata of a byte-level tokenizer whose split is `pre`'s, with the chat's own tokens and a template.
pub fn tokenizer(pre: &str) -> Vec<(String, G)> {
    let text = |s: &str| G::String(s.to_string());
    let mut tokens = byte_tokens();
    tokens.extend(
        [
            "<|im_start|>",
            "<|im_end|>",
            "<|endoftext|>",
            "<|vision_start|>",
            "<|image_pad|>",
            "<|vision_end|>",
            "!!",
        ]
        .map(String::from),
    );
    assert_eq!(
        (tokens.len(), tokens[IMAGE as usize].as_str()),
        (VOCAB, "<|image_pad|>")
    );
    vec![
        ("tokenizer.ggml.model".to_string(), text("gpt2")),
        ("tokenizer.ggml.pre".into(), text(pre)),
        (
            "tokenizer.ggml.token_type".into(),
            G::Array(
                (0..VOCAB)
                    .map(|i| G::I32(if (256..262).contains(&i) { 3 } else { 1 }))
                    .collect(),
            ),
        ),
        (
            "tokenizer.ggml.tokens".into(),
            G::Array(tokens.iter().map(|t| text(t)).collect()),
        ),
        ("tokenizer.ggml.merges".into(), G::Array(vec![text("! !")])),
        ("tokenizer.ggml.eos_token_id".into(), G::U32(257)),
        ("tokenizer.chat_template".into(), text(TEMPLATE)),
    ]
}

/// Writes the two shards, [`FILES`], into `dir`.
pub fn write_model(dir: &Path) {
    write_body(dir, true);
    write_tower(&dir.join(TOWER));
}

/// The shards alone, the body's metadata with the sections an image's positions turn or without.
pub fn write_body(dir: &Path, sections: bool) {
    let f32 = GgmlDType::F32;
    let (heads, head_dim, index_dim, rot) = (2, 32, 32, 16);
    let (v_heads, state) = (2, 8);
    let mut t = vec![
        tensor("token_embd.weight", &[VOCAB, D], f32),
        tensor("output.weight", &[VOCAB, D], f32),
        tensor("output_hc_norm.weight", &[HC, D], f32),
        tensor("output_hc_down.weight", &[LOW_RANK, HC * D], f32),
        tensor("output_hc_up.weight", &[HC * D, LOW_RANK], f32),
    ];
    for il in 0..4 {
        let mut add = |name: &str, dims: &[usize]| t.push(tensor(&format!("blk.{il}.{name}"), dims, f32));
        for part in ["hc_attn", "hc_ffn"] {
            add(&format!("{part}_norm.weight"), &[HC, D]);
            add(&format!("{part}_down_inject.weight"), &[LOW_RANK + HC, HC * D]);
            add(&format!("{part}_up.weight"), &[HC * D, LOW_RANK]);
        }
        if il < 2 {
            add("attn_qkv_gate.weight", &[2 * state + 2 * v_heads * state, D]);
            add("ssm_beta_alpha.weight", &[2 * v_heads, D]);
            add("ssm_conv1d.weight", &[2 * state + v_heads * state, 4]);
            add("ssm_dt.bias", &[v_heads]);
            add("ssm_a", &[v_heads]);
            add("ssm_norm.weight", &[state]);
            add("ssm_out.weight", &[D, v_heads * state]);
        } else {
            add("attn_q.weight", &[heads * 2 * head_dim, D]);
            add("attn_k.weight", &[head_dim, D]);
            add("attn_v.weight", &[head_dim, D]);
            add("attn_q_norm.weight", &[head_dim]);
            add("attn_k_norm.weight", &[head_dim]);
            add("attn_output.weight", &[D, heads * head_dim]);
            add("indexer.q_proj.weight", &[2 * index_dim, D]);
            add("indexer.k_proj.weight", &[index_dim, D]);
            add("indexer.q_norm.weight", &[index_dim]);
            add("indexer.k_norm.weight", &[index_dim]);
        }
        if il == 1 {
            add("ple_key.weight", &[HC * D, 32]);
            add("ple_value.weight", &[D, 32]);
            add("ple_norm_key.weight", &[HC, D]);
            add("ple_norm_query.weight", &[HC, D]);
            add("ple_norm_conv.weight", &[HC, D]);
            add("ple_conv1d.weight", &[HC * D, 4]);
        }
        if il == 3 {
            add("nextn.eh_proj.weight", &[D, 2 * D]);
            add("nextn.enorm.weight", &[D]);
            add("nextn.hnorm.weight", &[HC * D]);
            add("nextn.hc_head_norm.weight", &[HC, D]);
            add("nextn.hc_head_down.weight", &[LOW_RANK, HC * D]);
            add("nextn.hc_head_up.weight", &[HC * D, LOW_RANK]);
        }
        add("ffn_gate_inp.weight", &[4, D]);
        add("ffn_gate_inp_shexp.weight", &[D]);
        for part in ["gate", "up", "down"] {
            add(&format!("ffn_{part}_shexp.weight"), &[D, D]);
        }
        for part in ["gate", "up", "down"] {
            let name = format!("blk.{il}.ffn_{part}_exps.weight");
            t.push(tensor(&name, &[4, D, D], GgmlDType::Q8_0));
        }
    }

    let text = |s: &str| G::String(s.to_string());
    let u64s = |v: &[u64]| G::Array(v.iter().map(|&n| G::U64(n)).collect());
    let mut meta: Vec<(String, G)> = vec![("general.architecture".into(), text("qwen4exp"))];
    for (key, n) in [
        ("block_count", 4),
        ("nextn_predict_layers", 1),
        ("embedding_length", D),
        ("hyper_connection.count", HC),
        ("hyper_connection.low_rank", LOW_RANK),
        ("ssm.group_count", 1),
        ("ssm.time_step_rank", v_heads),
        ("ssm.state_size", state),
        ("ssm.conv_kernel", 4),
        ("ssm.inner_size", v_heads * state),
        ("attention.head_count", heads),
        ("attention.head_count_kv", 1),
        ("attention.key_length", head_dim),
        ("attention.indexer.head_count", 2),
        ("attention.indexer.key_length", index_dim),
        ("attention.indexer.top_k", 16),
        ("rope.dimension_count", rot),
        ("expert_count", 4),
        ("expert_used_count", 2),
        ("expert_feed_forward_length", D),
        ("expert_shared_feed_forward_length", D),
        ("ple.ngram_size", 3),
        ("ple.heads_per_ngram", 2),
        ("ple.conv_kernel", 4),
        ("ple.eos_token_id", 258),
        ("ple.image_token_id", IMAGE as usize),
        ("embedding_length_per_layer_input", 8),
    ] {
        meta.push((format!("qwen4exp.{key}"), G::U32(n as u32)));
    }
    if sections {
        meta.push(("qwen4exp.rope.dimension_sections".into(), u64s(&[3, 3, 2, 0])));
    }
    meta.extend([
        ("qwen4exp.attention.layer_norm_rms_epsilon".to_string(), G::F32(1e-6)),
        ("qwen4exp.rope.freq_base".into(), G::F32(10_000.0)),
        ("qwen4exp.attention.compress_ratios".into(), u64s(&[0, 0, 4, 4])),
        (
            "qwen4exp.attention.recurrent_layers".into(),
            G::Array([true, true, false, false].map(G::Bool).into()),
        ),
        ("qwen4exp.ple.layers".into(), u64s(&[1])),
        (
            "qwen4exp.ple.layer_multipliers".into(),
            u64s(&[7919, 104_729, 1_299_709]),
        ),
        ("qwen4exp.ple.head_offsets".into(), u64s(&[0, 31, 68, 109])),
        ("qwen4exp.ple.head_vocab_sizes".into(), u64s(&[31, 37, 41, 43])),
    ]);
    meta.extend(tokenizer("qwen4"));
    write(&dir.join(FILES[0]), &meta, &t);
    let engram = tensor("per_layer_token_embd.weight", &[152, 8], f32);
    write(&dir.join(FILES[1]), &[], &[engram]);
}

fn write_tower(path: &Path) {
    const V: usize = 16;
    let f32 = GgmlDType::F32;
    let mut t = vec![
        tensor("v.patch_embd.weight", &[V, 3, 16, 16], f32),
        tensor("v.patch_embd.weight.1", &[V, 3, 16, 16], f32),
        tensor("v.patch_embd.bias", &[V], f32),
        tensor("v.position_embd.weight", &[9, V], f32),
    ];
    let norm = |name: &str| ["weight", "bias"].map(|part| tensor(&format!("{name}.{part}"), &[V], f32));
    let linear = |name: &str, out: usize, inputs: usize| {
        [
            tensor(&format!("{name}.weight"), &[out, inputs], f32),
            tensor(&format!("{name}.bias"), &[out], f32),
        ]
    };
    t.extend(norm("v.blk.0.ln1"));
    t.extend(linear("v.blk.0.attn_qkv", 3 * V, V));
    t.extend(linear("v.blk.0.attn_out", V, V));
    t.extend(norm("v.blk.0.ln2"));
    t.extend(linear("v.blk.0.ffn_up", 24, V));
    t.extend(linear("v.blk.0.ffn_down", V, 24));
    t.extend(norm("v.post_ln"));
    t.extend(linear("mm.0", 4 * V, 4 * V));
    t.extend(linear("mm.2", D, 4 * V));
    let halves = || G::Array(vec![G::F32(0.5); 3]);
    let mut meta = vec![
        (
            "clip.projector_type".to_string(),
            G::String("qwen3vl_merger".to_string()),
        ),
        ("clip.vision.attention.layer_norm_epsilon".into(), G::F32(1e-6)),
        ("clip.vision.image_mean".into(), halves()),
        ("clip.vision.image_std".into(), halves()),
    ];
    for (key, n) in [
        ("patch_size", 16),
        ("spatial_merge_size", 2),
        ("embedding_length", V),
        ("attention.head_count", 2),
        ("feed_forward_length", 24),
        ("projection_dim", D),
        ("block_count", 1),
    ] {
        meta.push((format!("clip.vision.{key}"), G::U32(n as u32)));
    }
    write(path, &meta, &t);
}

/// A PNG of `cols` by `rows` tokens of 32 pixels, of a pattern `seed` makes.
pub fn png(seed: u8, rows: usize, cols: usize) -> Vec<u8> {
    let of = |x: u32, y: u32| {
        let n = (x / 8 * 31 + y / 8 * 17) as u8;
        image::Rgb([n.wrapping_mul(seed), n ^ seed, n.wrapping_add(seed)])
    };
    let picture = image::RgbImage::from_fn(cols as u32 * 32, rows as u32 * 32, of);
    let mut out = std::io::Cursor::new(Vec::new());
    picture.write_to(&mut out, image::ImageFormat::Png).unwrap();
    out.into_inner()
}
