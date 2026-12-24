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

//! The GGUF metadata reader on files written here (moqui-ml's `weights::hf` tests check it against candle's writer).

use super::*;
use crate::store::scratch::Scratch;

enum V<'a> {
    U32(u32),
    U64(u64),
    Str(&'a str),
    /// An array of u32.
    Arr(&'a [u32]),
    /// An array of strings (a tokenizer's tokens).
    Strs(&'a [&'a str]),
}

fn string(out: &mut Vec<u8>, text: &str) {
    out.extend_from_slice(&(text.len() as u64).to_le_bytes());
    out.extend_from_slice(text.as_bytes());
}

fn gguf(entries: &[(&str, V<'_>)]) -> Vec<u8> {
    let mut out = b"GGUF".to_vec();
    out.extend_from_slice(&3u32.to_le_bytes());
    out.extend_from_slice(&0u64.to_le_bytes());
    out.extend_from_slice(&(entries.len() as u64).to_le_bytes());
    for (key, value) in entries {
        string(&mut out, key);
        match value {
            V::U32(v) => {
                out.extend_from_slice(&4u32.to_le_bytes());
                out.extend_from_slice(&v.to_le_bytes());
            }
            V::U64(v) => {
                out.extend_from_slice(&10u32.to_le_bytes());
                out.extend_from_slice(&v.to_le_bytes());
            }
            V::Str(text) => {
                out.extend_from_slice(&8u32.to_le_bytes());
                string(&mut out, text);
            }
            V::Arr(items) => {
                out.extend_from_slice(&9u32.to_le_bytes());
                out.extend_from_slice(&4u32.to_le_bytes());
                out.extend_from_slice(&(items.len() as u64).to_le_bytes());
                for item in *items {
                    out.extend_from_slice(&item.to_le_bytes());
                }
            }
            V::Strs(items) => {
                out.extend_from_slice(&9u32.to_le_bytes());
                out.extend_from_slice(&8u32.to_le_bytes());
                out.extend_from_slice(&(items.len() as u64).to_le_bytes());
                for item in *items {
                    string(&mut out, item);
                }
            }
        }
    }
    out
}

#[test]
fn a_chat_models_working_memory_comes_from_its_metadata() {
    let dir = Scratch::new("gguf");
    let template = "{% for message in messages %}".repeat(200);
    let path = dir.write(
        "tiny.gguf",
        &gguf(&[
            ("general.architecture", V::Str("qwen3")),
            ("tokenizer.ggml.tokens", V::Strs(&["a", "b", "<|im_end|>"])),
            ("tokenizer.chat_template", V::Str(&template)),
            ("qwen3.block_count", V::U32(1)),
            ("qwen3.attention.head_count", V::U32(4)),
            ("qwen3.attention.head_count_kv", V::U32(2)),
            ("qwen3.attention.key_length", V::U32(16)),
        ]),
    );
    // 1 layer x 2 key/value heads x 16 x (key, value) x f32 a token, half again, and 256 MiB
    assert_eq!(chat_working_bytes(&path, 1000), Some(256 * 1000 * 3 / 2 + (256 << 20)));
    // the key/value heads a layer at a time, and the head's size from the embedding
    let path = dir.write(
        "layers.gguf",
        &gguf(&[
            ("general.architecture", V::Str("llama")),
            ("llama.block_count", V::U64(2)),
            ("llama.attention.head_count", V::U32(4)),
            ("llama.attention.head_count_kv", V::Arr(&[1, 1])),
            ("llama.embedding_length", V::U32(64)),
        ]),
    );
    assert_eq!(
        chat_working_bytes(&path, 10),
        Some(2 * 16 * 8 * 10 * 3 / 2 + (256 << 20))
    );
}

#[test]
fn another_architecture_a_crafted_file_or_not_a_gguf_sizes_nothing() {
    let dir = Scratch::new("gguf-refused");
    let other = dir.write(
        "phi.gguf",
        &gguf(&[
            ("general.architecture", V::Str("phi3")),
            ("phi3.block_count", V::U32(1)),
        ]),
    );
    assert_eq!(chat_working_bytes(&other, 8192), None);
    // sizes that multiply past 64 bits are refused, never wrapped round to a small one
    let huge = dir.write(
        "huge.gguf",
        &gguf(&[
            ("general.architecture", V::Str("qwen3")),
            ("qwen3.block_count", V::U32(4)),
            ("qwen3.attention.head_count", V::U32(4)),
            ("qwen3.attention.head_count_kv", V::U64(1 << 40)),
            ("qwen3.attention.key_length", V::U64(1 << 40)),
        ]),
    );
    assert_eq!(chat_working_bytes(&huge, 8192), None);
    // a string's length past the file's end
    let mut long = gguf(&[("general.architecture", V::Str("qwen3"))]);
    let at = long.len() - 5 - 8;
    long[at..at + 8].copy_from_slice(&u64::MAX.to_le_bytes());
    assert_eq!(chat_working_bytes(&dir.write("long.gguf", &long), 8192), None);
    // cut short, and not a GGUF at all
    let full = gguf(&[
        ("general.architecture", V::Str("qwen3")),
        ("qwen3.block_count", V::U32(1)),
    ]);
    assert_eq!(
        chat_working_bytes(&dir.write("cut.gguf", &full[..full.len() - 2]), 8192),
        None
    );
    assert_eq!(
        chat_working_bytes(&dir.write("x.gguf", b"PK\x03\x04 a zip"), 8192),
        None
    );
}

/// A GGUF of `version` with `meta` and a tensor table of (name, dims, type), followed by `data` bytes of tensor data.
fn with_tensors(version: u32, meta: &[(&str, V<'_>)], tensors: &[(&str, &[u64], u32)], data: usize) -> Vec<u8> {
    let mut out = gguf(meta);
    out[4..8].copy_from_slice(&version.to_le_bytes());
    out[8..16].copy_from_slice(&(tensors.len() as u64).to_le_bytes());
    for (name, dims, kind) in tensors {
        string(&mut out, name);
        out.extend_from_slice(&(dims.len() as u32).to_le_bytes());
        for d in *dims {
            out.extend_from_slice(&d.to_le_bytes());
        }
        out.extend_from_slice(&kind.to_le_bytes());
        out.extend_from_slice(&0u64.to_le_bytes());
    }
    out.extend(std::iter::repeat_n(0u8, data));
    out
}

/// The quantized tensors' bytes come from the table, the metadata passed over (a vocabulary of strings among it); f32
/// tensors are not counted.
#[test]
fn the_quantized_bytes_are_the_tables_quantized_tensors() {
    let dir = Scratch::new("gguf-quantized");
    let meta = [
        ("general.architecture", V::Str("qwen3")),
        ("tokenizer.ggml.tokens", V::Strs(&["a", "bc", "def"])),
        ("qwen3.block_count", V::U32(2)),
        ("ids", V::Arr(&[1, 2, 3])),
        ("big", V::U64(7)),
    ];
    let tensors: [(&str, &[u64], u32); 3] = [("w", &[256, 4], 8), ("k", &[256, 2], 12), ("norm", &[4], 0)];
    let path = dir.write("ok.gguf", &with_tensors(3, &meta, &tensors, 4096));
    assert_eq!(quantized_bytes(&path), Some(1024 / 32 * 34 + 512 / 256 * 144));
    assert_eq!(quantized_bytes_except(&path, &["k", "x"]), Some(1024 / 32 * 34));
}

#[test]
fn nemochonk_counts_mxfp4_experts() {
    let dir = Scratch::new("gguf-nemochonk");
    let tensors: [(&str, &[u64], u32); 1] = [("blk.3.ffn_up_exps.weight", &[64, 3, 4], 39)];
    let path = dir.write("nemochonk.gguf", &with_tensors(3, &[], &tensors, 4096));
    assert_eq!(quantized_bytes(&path), Some(2 * 3 * 4 * 17));
}

#[test]
fn glimmer_mixed_quantization_counts_iq1_s_and_q2_0_but_skips_dense_embeddings() {
    let dir = Scratch::new("gguf-glimmer");
    let tensors: [(&str, &[u64], u32); 3] = [
        ("token_embd.weight", &[256, 2], 30),
        ("blk.0.attn_q.weight", &[256, 3], 19),
        ("blk.1.ffn_up.weight", &[64, 2], 42),
    ];
    let path = dir.write("glimmer.gguf", &with_tensors(3, &[], &tensors, 4096));
    assert_eq!(quantized_bytes(&path), Some(3 * 50 + 2 * 18));
    assert_eq!(quantized_bytes_except(&path, &["blk.1.ffn_up.weight"]), Some(3 * 50));
}

/// A crafted or foreign table is refused, never read past the file nor counted past it.
#[test]
fn a_bad_table_is_refused_and_the_count_held_to_the_files_size() {
    let dir = Scratch::new("gguf-refused");
    let at = |name: &str, bytes: Vec<u8>| quantized_bytes(&dir.write(name, &bytes));
    let one = |dims: &'static [u64], kind: u32| [("w", dims, kind)];
    assert_eq!(
        at("dims.gguf", with_tensors(3, &[], &one(&[1, 1, 1, 1, 32], 8), 64)),
        None
    );
    assert_eq!(at("type.gguf", with_tensors(3, &[], &one(&[32], 99), 64)), None);
    assert_eq!(
        at("overflow.gguf", with_tensors(3, &[], &one(&[u64::MAX, 2], 8), 64)),
        None
    );
    assert_eq!(at("v1.gguf", with_tensors(1, &[], &one(&[32], 8), 64)), None);
    assert_eq!(at("v4.gguf", with_tensors(4, &[], &one(&[32], 8), 64)), None);
    let mut truncated = with_tensors(3, &[], &one(&[32], 8), 0);
    truncated.truncate(truncated.len() - 4);
    assert_eq!(at("truncated.gguf", truncated), None);
    // a string longer than the file
    let mut long = gguf(&[]);
    long[16..24].copy_from_slice(&1u64.to_le_bytes());
    string(&mut long, "key");
    long.extend_from_slice(&8u32.to_le_bytes());
    long.extend_from_slice(&(u64::MAX / 2).to_le_bytes());
    assert_eq!(at("string.gguf", long), None);
    // more tensors than the rest of the file could hold entries for
    let mut many = with_tensors(3, &[], &one(&[32], 8), 0);
    many[8..16].copy_from_slice(&(1u64 << 40).to_le_bytes());
    assert_eq!(at("many.gguf", many), None);
    // tensors far larger than the file (entries a crafted file may overlap): held to the file's size
    let huge = with_tensors(3, &[], &[("a", &[1 << 40], 8), ("b", &[1 << 40], 8)], 64);
    let len = huge.len() as u64;
    let counted = at("huge.gguf", huge).expect("reads");
    assert!(counted < len, "{counted} of a {len} byte file");
}
