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

//! A GGUF's metadata, read without the engine (plans/archive/ML-Helper.md §2.1): the server sizes a chat model added by
//! hand from it (plans/archive/Machine-Learning.md §2.11, "Adding one") while the engine runs in a helper. Only the
//! key/value header is read, each length bounded by the file's size, so a crafted file is refused rather than read
//! past its end or into memory it does not have; the tensors are never read. The tensor table is read for the bytes of
//! the quantized tensors ([`quantized_bytes`]), which the engine maps on the CPU rather than copies.

use std::collections::BTreeMap;
use std::io::{BufReader, Read, Seek};
use std::path::Path;

/// The architectures whose GGUFs the engine reads with transformers' names (`moqui_ml::weights::hf::ARCHITECTURES`).
pub const ARCHITECTURES: [&str; 3] = ["llama", "qwen2", "qwen3"];

/// The context a chat script runs a model with when nothing sets one (`ml/chat.js`), and so what its working memory
/// is measured at.
pub const DEFAULT_CHAT_CONTEXT: u64 = 8192;

/// The most metadata entries read.
const MAX_ENTRIES: u64 = 1 << 20;

/// A metadata value: what sizing needs (numbers, strings), the rest passed over.
#[derive(Debug, Clone, PartialEq)]
enum Value {
    Number(f64),
    Text(String),
    /// An array's first number (a per-layer array: some converters write the key/value heads so).
    First(Option<f64>),
    Other,
}

/// The working memory a chat session of the GGUF at `path` needs at `context` tokens: its key/value cache at f32 (a
/// key and a value per layer, of the key/value heads' size, a token), half again for a buffer as it grows, and 256 MiB
/// for the rest. `None` when the file is not a GGUF of a known architecture, or its sizes overflow (a crafted file).
pub fn chat_working_bytes(path: &Path, context: u64) -> Option<u64> {
    let meta = metadata(path)?;
    let arch = match meta.get("general.architecture")? {
        Value::Text(arch) if ARCHITECTURES.contains(&arch.as_str()) => arch.clone(),
        _ => return None,
    };
    let n = |key: &str| match meta.get(&format!("{arch}.{key}"))? {
        Value::Number(v) | Value::First(Some(v)) => Some(*v as u64),
        _ => None,
    };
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

/// The most dimensions a tensor has (ggml's `GGML_MAX_DIMS`).
const MAX_DIMS: u32 = 4;

/// The fewest bytes a tensor's entry in the table takes: its name's length, its dims' count, its type and offset.
const MIN_TENSOR_ENTRY: u64 = 8 + 4 + 4 + 8;

/// How deep arrays of arrays are passed over (candle reads up to 64; no file writes more than one).
const MAX_ARRAY_DEPTH: u32 = 8;

/// The bytes of the quantized tensors of the GGUF at `path`, by its tensor table (each tensor's elements over its type's
/// block, times the block's bytes): what a load on the CPU maps rather than copies, while its f32, f16 and bf16 tensors
/// are dequantized into memory of their own. The metadata is passed over unread, so a tokenizer's vocabulary costs only
/// its lengths. At most the file's size, whatever the table says (entries may overlap in a crafted file). `None` when
/// the file is not a GGUF of version 2 or 3, does not read, or has a type not known here. A version 1 file (before
/// 2023, which no converter writes now) counts none, though candle maps it.
pub fn quantized_bytes(path: &Path) -> Option<u64> {
    quantized_bytes_except(path, &[])
}

/// [`quantized_bytes`] less the tensors named in `except` (Qwen4's `token_embd.weight`, which it reads by row rather
/// than maps).
pub fn quantized_bytes_except(path: &Path, except: &[&str]) -> Option<u64> {
    let mut total = 0u64;
    let size = visit_tensors(path, |name, _, _, quantized| {
        if !except.contains(&name) {
            total = total.saturating_add(quantized);
        }
        Some(())
    })?;
    Some(total.min(size))
}

/// Visit a GGUF's tensor table without loading tensor data or the tokenizer. Reports the name, ggml type,
/// element count and compressed bytes (zero for dense types). Returns the file size or `None` when the
/// header cannot be read or the visitor rejects a tensor. As for [`quantized_bytes`], a crafted table
/// can describe more data than the file holds, so callers must bound their totals.
pub fn visit_tensors(path: &Path, mut visit: impl FnMut(&str, u32, u64, u64) -> Option<()>) -> Option<u64> {
    let (mut reader, tensors, entries) = open(path)?;
    let size = reader.left;
    for _ in 0..entries {
        let len = reader.u64()?;
        reader.skip(len)?;
        let kind = u32::from_le_bytes(reader.bytes()?);
        reader.pass(kind, 0)?;
    }
    if tensors > reader.left / MIN_TENSOR_ENTRY {
        return None;
    }
    // ggml stores names in 64 bytes. Allow longer converter names but never allocate from the table.
    let mut buf = [0u8; 1024];
    for _ in 0..tensors {
        let len = reader.u64()?;
        reader.take(len)?;
        let name = buf.get_mut(..usize::try_from(len).ok()?)?;
        reader.input.read_exact(name).ok()?;
        let name = std::str::from_utf8(name).ok()?;
        let dims = u32::from_le_bytes(reader.bytes()?);
        if dims > MAX_DIMS {
            return None;
        }
        let mut elements = 1u64;
        for _ in 0..dims {
            elements = elements.checked_mul(reader.u64()?)?;
        }
        let kind = u32::from_le_bytes(reader.bytes()?);
        let _offset = reader.u64()?;
        let (block, bytes) = block_of(kind)?;
        if !elements.is_multiple_of(block) {
            return None;
        }
        visit(name, kind, elements, (elements / block).checked_mul(bytes)?)?;
    }
    Some(size)
}

/// A GGUF tensor type's block (elements) and its bytes; 0 bytes for the dense types (f32, f16, bf16), which are not
/// counted. ggml's `type_traits`.
fn block_of(kind: u32) -> Option<(u64, u64)> {
    Some(match kind {
        0 | 1 | 30 => (1, 0),
        2 => (32, 18),
        3 => (32, 20),
        6 => (32, 22),
        7 => (32, 24),
        8 => (32, 34),
        9 => (32, 36),
        10 => (256, 84),
        11 => (256, 110),
        12 => (256, 144),
        13 => (256, 176),
        14 => (256, 210),
        15 => (256, 292),
        16 => (256, 66),
        17 => (256, 74),
        18 => (256, 98),
        19 => (256, 50),
        20 => (32, 18),
        21 => (256, 110),
        22 => (256, 82),
        23 => (256, 136),
        29 => (256, 56),
        39 => (32, 17), // MXFP4
        42 => (64, 18),
        _ => return None,
    })
}

/// The GGUF at `path` (versions 2 and 3) opened past its magic and version, with its tensor and metadata counts.
fn open(path: &Path) -> Option<(Reader<BufReader<std::fs::File>>, u64, u64)> {
    let file = std::fs::File::open(path).ok()?;
    let len = file.metadata().ok()?.len();
    let mut reader = Reader {
        input: BufReader::new(file),
        left: len,
    };
    if reader.bytes::<4>()? != *b"GGUF" {
        return None;
    }
    let version = u32::from_le_bytes(reader.bytes()?);
    if !(2..=3).contains(&version) {
        return None;
    }
    let tensors = reader.u64()?;
    let entries = reader.u64()?;
    if entries > MAX_ENTRIES {
        return None;
    }
    Some((reader, tensors, entries))
}

/// The metadata of the GGUF at `path` (versions 2 and 3), or `None` when it is not one or does not read.
fn metadata(path: &Path) -> Option<BTreeMap<String, Value>> {
    let (mut reader, _tensors, entries) = open(path)?;
    let mut meta = BTreeMap::new();
    for _ in 0..entries {
        let key = reader.string()?;
        let kind = u32::from_le_bytes(reader.bytes()?);
        let value = reader.value(kind, true)?;
        meta.insert(key, value);
    }
    Some(meta)
}

/// The file's bytes, never past its end.
struct Reader<R> {
    input: R,
    left: u64,
}

impl<R: Read + Seek> Reader<R> {
    fn take(&mut self, n: u64) -> Option<()> {
        self.left = self.left.checked_sub(n)?;
        Some(())
    }

    fn bytes<const N: usize>(&mut self) -> Option<[u8; N]> {
        self.take(N as u64)?;
        let mut buf = [0u8; N];
        self.input.read_exact(&mut buf).ok()?;
        Some(buf)
    }

    fn u64(&mut self) -> Option<u64> {
        Some(u64::from_le_bytes(self.bytes()?))
    }

    fn skip(&mut self, n: u64) -> Option<()> {
        self.take(n)?;
        self.input.seek_relative(i64::try_from(n).ok()?).ok()
    }

    /// Passes over a metadata value of GGUF type `kind` without keeping it (`depth`: arrays it is in).
    fn pass(&mut self, kind: u32, depth: u32) -> Option<()> {
        let fixed = match kind {
            0 | 1 | 7 => 1,
            2 | 3 => 2,
            4..=6 => 4,
            10..=12 => 8,
            8 => {
                let len = self.u64()?;
                return self.skip(len);
            }
            9 => {
                if depth >= MAX_ARRAY_DEPTH {
                    return None;
                }
                let inner = u32::from_le_bytes(self.bytes()?);
                let count = self.u64()?;
                // each element takes at least a byte: a count past what is left is a crafted file
                if count > self.left {
                    return None;
                }
                return match inner {
                    8 | 9 => (0..count).try_for_each(|_| self.pass(inner, depth + 1)),
                    _ => {
                        let size = match inner {
                            0 | 1 | 7 => 1,
                            2 | 3 => 2,
                            4..=6 => 4,
                            10..=12 => 8,
                            _ => return None,
                        };
                        self.skip(count.checked_mul(size)?)
                    }
                };
            }
            _ => return None,
        };
        self.skip(fixed)
    }

    fn string(&mut self) -> Option<String> {
        let len = self.u64()?;
        String::from_utf8(self.read_len(len)?).ok()
    }

    /// `len` bytes, never past the file's end.
    fn read_len(&mut self, len: u64) -> Option<Vec<u8>> {
        self.take(len)?;
        let mut buf = vec![0u8; usize::try_from(len).ok()?];
        self.input.read_exact(&mut buf).ok()?;
        Some(buf)
    }

    /// A value of GGUF type `kind`; an array's elements read as its first number (`top`: not inside another array).
    fn value(&mut self, kind: u32, top: bool) -> Option<Value> {
        let number = |v: f64| Some(Value::Number(v));
        match kind {
            0 => number(f64::from(self.bytes::<1>()?[0])),
            1 => number(f64::from(i8::from_le_bytes(self.bytes()?))),
            2 => number(f64::from(u16::from_le_bytes(self.bytes()?))),
            3 => number(f64::from(i16::from_le_bytes(self.bytes()?))),
            4 => number(f64::from(u32::from_le_bytes(self.bytes()?))),
            5 => number(f64::from(i32::from_le_bytes(self.bytes()?))),
            6 => number(f64::from(f32::from_le_bytes(self.bytes()?))),
            7 => {
                self.skip(1)?;
                Some(Value::Other)
            }
            8 => {
                let len = self.u64()?;
                if top {
                    self.take(len)?;
                    let mut buf = vec![0u8; usize::try_from(len).ok()?];
                    self.input.read_exact(&mut buf).ok()?;
                    Some(String::from_utf8(buf).map_or(Value::Other, Value::Text))
                } else {
                    self.skip(len)?;
                    Some(Value::Other)
                }
            }
            9 => {
                if !top {
                    // arrays of arrays: no metadata sizing reads names them
                    return None;
                }
                let inner = u32::from_le_bytes(self.bytes()?);
                let count = self.u64()?;
                // each element takes at least a byte: a count past what is left is a crafted file
                if count > self.left {
                    return None;
                }
                let mut first = None;
                for i in 0..count {
                    let value = self.value(inner, false)?;
                    if i == 0 {
                        if let Value::Number(v) = value {
                            first = Some(v);
                        }
                    }
                }
                Some(Value::First(first))
            }
            10 => number(u64::from_le_bytes(self.bytes()?) as f64),
            11 => number(i64::from_le_bytes(self.bytes()?) as f64),
            12 => number(f64::from_le_bytes(self.bytes()?)),
            _ => None,
        }
    }
}

#[cfg(test)]
#[path = "gguf_tests.rs"]
mod tests;
