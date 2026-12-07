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

//! The safetensors reader (plans/Machine-Learning.md §2.1.2, Weights): the header is read and checked, then each tensor's
//! bytes are read from the file on their own, so a load needs no memory map and holds at most one tensor's raw bytes
//! beside the converted ones. A sharded checkpoint's `model.safetensors.index.json` names its shards.

use std::collections::BTreeMap;
use std::fs::File;
use std::io::{Read, Seek, SeekFrom};
use std::path::{Component, Path, PathBuf};

use crate::tensor::{DType, Tensor};

use super::{has_ext, target_dtype, LoadOptions, Weight};
use crate::error::{Error, Result};

/// A header larger than this is refused (safetensors' own limit).
const MAX_HEADER: u64 = 100_000_000;

/// The tensors of one safetensors file.
pub(super) struct FileTensors {
    pub tensors: Vec<(String, Weight)>,
    pub metadata: BTreeMap<String, String>,
    /// The dtype the floating point tensors were loaded at.
    pub dtype: DType,
}

struct Entry {
    name: String,
    dtype: DType,
    shape: Vec<usize>,
    start: u64,
    end: u64,
}

pub(super) struct Header {
    entries: Vec<Entry>,
    metadata: BTreeMap<String, String>,
    data_start: u64,
    /// The header's bytes, its length prefix included, for the file's identity.
    pub bytes: Vec<u8>,
}

/// The safetensors files of a load, canonical: an index's shards (unique, in order), or the files as given.
pub(super) fn shard_files(files: &[PathBuf], root: Option<&Path>) -> Result<Vec<PathBuf>> {
    let mut out = Vec::new();
    for file in files {
        if has_ext(file, "json") {
            for shard in index_shards(file, root)? {
                if !out.contains(&shard) {
                    out.push(shard);
                }
            }
        } else if has_ext(file, "safetensors") {
            if !out.contains(file) {
                out.push(file.clone());
            }
        } else {
            return Err(Error::format(
                file,
                "not a .safetensors, .gguf or model.safetensors.index.json file",
            ));
        }
    }
    Ok(out)
}

/// The shard files a `model.safetensors.index.json` names in its `weight_map`, relative to the index's directory and
/// canonical. A name must be a plain relative path (no root, drive, `..` or `.`), and the resolved file, symlinks
/// followed, must be inside `root` when one is given.
pub(super) fn index_shards(index: &Path, root: Option<&Path>) -> Result<Vec<PathBuf>> {
    let text = std::fs::read_to_string(index).map_err(|e| Error::io(index, e))?;
    let json: serde_json::Value = serde_json::from_str(&text).map_err(|e| Error::format(index, e))?;
    let Some(map) = json.get("weight_map").and_then(|m| m.as_object()) else {
        return Err(Error::format(index, "no weight_map object"));
    };
    let dir = index.parent().unwrap_or(Path::new("."));
    let mut names: Vec<&str> = Vec::new();
    for (tensor, file) in map {
        let Some(file) = file.as_str() else {
            return Err(Error::format(
                index,
                format!("weight_map entry '{tensor}' is not a file name"),
            ));
        };
        if !names.contains(&file) {
            names.push(file);
        }
    }
    names.sort_unstable();
    let mut shards = Vec::with_capacity(names.len());
    for name in names {
        let plain = Path::new(name).components().all(|c| matches!(c, Component::Normal(_)));
        if !plain || name.contains(':') || name.contains('\\') || !name.ends_with(".safetensors") {
            return Err(Error::format(
                index,
                format!("shard '{name}' is not a plain relative .safetensors path"),
            ));
        }
        let path = dir.join(name);
        let path = path.canonicalize().map_err(|e| Error::io(&path, e))?;
        super::check_root(&path, root)?;
        shards.push(path);
    }
    Ok(shards)
}

/// The file's header: its tensors' dtypes, shapes and byte ranges, checked against the file's size.
pub(super) fn read_header(path: &Path, file: &mut File) -> Result<Header> {
    let size = file.metadata().map_err(|e| Error::io(path, e))?.len();
    let mut len = [0u8; 8];
    file.read_exact(&mut len).map_err(|e| Error::io(path, e))?;
    let n = u64::from_le_bytes(len);
    if n > MAX_HEADER || n + 8 > size {
        return Err(Error::format(
            path,
            format!("bad safetensors header length {n} for a file of {size} bytes"),
        ));
    }
    let mut bytes = vec![0u8; 8 + n as usize];
    bytes[..8].copy_from_slice(&len);
    file.read_exact(&mut bytes[8..]).map_err(|e| Error::io(path, e))?;
    let json: serde_json::Value = serde_json::from_slice(&bytes[8..]).map_err(|e| Error::format(path, e))?;
    let Some(object) = json.as_object() else {
        return Err(Error::format(path, "the safetensors header is not an object"));
    };
    let data_start = 8 + n;
    let data_len = size - data_start;
    let mut entries = Vec::with_capacity(object.len());
    let mut metadata = BTreeMap::new();
    for (name, info) in object {
        if name == "__metadata__" {
            if let Some(m) = info.as_object() {
                for (k, v) in m {
                    metadata.insert(
                        k.clone(),
                        v.as_str().map(str::to_string).unwrap_or_else(|| v.to_string()),
                    );
                }
            }
            continue;
        }
        entries.push(entry(path, name, info, data_len)?);
    }
    Ok(Header {
        entries,
        metadata,
        data_start,
        bytes,
    })
}

fn entry(path: &Path, name: &str, info: &serde_json::Value, data_len: u64) -> Result<Entry> {
    let bad = |what: &str| Error::format(path, format!("tensor '{name}': {what}"));
    let dtype = match info.get("dtype").and_then(|d| d.as_str()) {
        Some("F64") => DType::F64,
        Some("F32") => DType::F32,
        Some("F16") => DType::F16,
        Some("BF16") => DType::BF16,
        Some("I64") => DType::I64,
        Some("I32") => DType::I32,
        Some("I16") => DType::I16,
        Some("U32") => DType::U32,
        Some("U8") | Some("BOOL") => DType::U8,
        Some("F8_E4M3") => DType::F8E4M3,
        Some(other) => return Err(bad(&format!("dtype {other} is not one candle has"))),
        None => return Err(bad("no dtype")),
    };
    let Some(shape) = info.get("shape").and_then(|s| s.as_array()) else {
        return Err(bad("no shape"));
    };
    let shape: Option<Vec<usize>> = shape
        .iter()
        .map(|d| d.as_u64().and_then(|d| usize::try_from(d).ok()))
        .collect();
    let Some(shape) = shape else {
        return Err(bad("a dimension is not a count"));
    };
    let offsets: Vec<Option<u64>> = match info.get("data_offsets").and_then(|o| o.as_array()) {
        Some(o) => o.iter().map(|v| v.as_u64()).collect(),
        None => Vec::new(),
    };
    let [Some(start), Some(end)] = offsets[..] else {
        return Err(bad("data_offsets is not [start, end]"));
    };
    let elems: Option<usize> = shape.iter().try_fold(1usize, |acc, &d| acc.checked_mul(d));
    let bytes = elems
        .and_then(|e| e.checked_mul(dtype.size_in_bytes()))
        .map(|b| b as u64);
    if end < start || end > data_len || bytes != Some(end - start) {
        return Err(bad(&format!(
            "data_offsets [{start}, {end}] do not fit its shape {shape:?} {dtype:?} in the file"
        )));
    }
    Ok(Entry {
        name: name.to_string(),
        dtype,
        shape,
        start,
        end,
    })
}

/// Reads every tensor of one file, converting floating point tensors to the load's dtype.
pub(super) fn read(path: &Path, options: &LoadOptions) -> Result<FileTensors> {
    let mut file = File::open(path).map_err(|e| Error::io(path, e))?;
    let header = read_header(path, &mut file)?;
    let file_dtype = header
        .entries
        .iter()
        .map(|e| e.dtype)
        .find(|d| d.is_float())
        .unwrap_or(DType::F32);
    let dtype = target_dtype(options.dtype, file_dtype, &options.device);
    let mut tensors = Vec::with_capacity(header.entries.len());
    let mut raw = Vec::new();
    for entry in &header.entries {
        raw.resize((entry.end - entry.start) as usize, 0);
        file.seek(SeekFrom::Start(header.data_start + entry.start))
            .map_err(|e| Error::io(path, e))?;
        file.read_exact(&mut raw).map_err(|e| Error::io(path, e))?;
        let fail = |e: crate::tensor::Error| Error::format(path, format!("tensor '{}': {e}", entry.name));
        // a dtype the device does not compute in (bf16 on NVIDIA's Vulkan) is read on the engine's CPU, converted there
        // and moved
        let staged = !options.device.supports_dtype(entry.dtype);
        let host;
        let made_on = if staged {
            host = options.device.host();
            &host
        } else {
            &options.device
        };
        let tensor = Tensor::from_raw_buffer(&raw, entry.dtype, &entry.shape, made_on).map_err(fail)?;
        // Each tensor's own target: with no dtype asked on a GPU, a mixed checkpoint keeps each tensor's dtype.
        let to = target_dtype(options.dtype, entry.dtype, &options.device);
        let tensor = if entry.dtype.is_float() && entry.dtype != to {
            tensor.to_dtype(to).map_err(fail)?
        } else {
            tensor
        };
        let tensor = if staged {
            tensor.to_device(&options.device).map_err(fail)?
        } else {
            tensor
        };
        tensors.push((entry.name.clone(), Weight::Dense(tensor)));
    }
    Ok(FileTensors {
        tensors,
        metadata: header.metadata,
        dtype,
    })
}
