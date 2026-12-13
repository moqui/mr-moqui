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
//! past its end or into memory it does not have; the tensors are never read.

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

/// The metadata of the GGUF at `path` (versions 2 and 3), or `None` when it is not one or does not read.
fn metadata(path: &Path) -> Option<BTreeMap<String, Value>> {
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
    let _tensors = reader.u64()?;
    let entries = reader.u64()?;
    if entries > MAX_ENTRIES {
        return None;
    }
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

    fn string(&mut self) -> Option<String> {
        let len = self.u64()?;
        self.take(len)?;
        let mut buf = vec![0u8; usize::try_from(len).ok()?];
        self.input.read_exact(&mut buf).ok()?;
        String::from_utf8(buf).ok()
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
