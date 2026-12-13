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
    let path = dir.write(
        "tiny.gguf",
        &gguf(&[
            ("general.architecture", V::Str("qwen3")),
            ("tokenizer.ggml.tokens", V::Strs(&["a", "b", "<|im_end|>"])),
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
