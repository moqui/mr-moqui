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
//! beside the converted ones. A quantizing load reads none up front: each tensor is a [`Lazy`], read at its first use
//! (the file reopened and its size and modified time checked) and kept dense, or for a linear weight quantized from
//! those bytes with only the quantized copy kept. A sharded checkpoint's `model.safetensors.index.json` names its
//! shards.

use std::collections::BTreeMap;
use std::fs::File;
use std::io::{Read, Seek, SeekFrom};
use std::path::{Component, Path, PathBuf};
use std::sync::{Arc, Mutex, PoisonError};
use std::time::SystemTime;

use candle_core::quantized::{GgmlDType, QTensor};

use crate::tensor::{DType, Device, Tensor};

use super::{has_ext, target_dtype, Held, LoadOptions, Weight};
use crate::error::{Error, Result};

/// A header larger than this is refused (safetensors' own limit).
const MAX_HEADER: u64 = 100_000_000;

/// The tensors of one safetensors file.
pub(super) struct FileTensors {
    pub tensors: Vec<(String, Held)>,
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

/// Reads every tensor of one file (those under [`LoadOptions::only`]), converting floating point tensors to the load's
/// dtype; a quantizing load reads none of them yet.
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
    let wanted = |e: &&Entry| options.only.as_deref().is_none_or(|only| e.name.starts_with(only));
    let mut tensors = Vec::with_capacity(header.entries.len());
    if options.quantize.is_some() {
        let meta = file.metadata().map_err(|e| Error::io(path, e))?;
        let source = Arc::new(Source {
            path: path.to_path_buf(),
            data_start: header.data_start,
            size: meta.len(),
            modified: meta.modified().ok(),
        });
        for entry in header.entries.iter().filter(wanted) {
            let lazy = Lazy {
                source: Arc::clone(&source),
                name: entry.name.clone(),
                dtype: entry.dtype,
                shape: entry.shape.clone(),
                start: entry.start,
                end: entry.end,
                kept: Mutex::new(Kept::default()),
            };
            tensors.push((entry.name.clone(), Held::Lazy(lazy)));
        }
    } else {
        let mut raw = Vec::new();
        for entry in header.entries.iter().filter(wanted) {
            read_raw(
                path,
                &mut file,
                header.data_start + entry.start,
                entry.end - entry.start,
                &mut raw,
            )?;
            let to = target_dtype(options.dtype, entry.dtype, &options.device);
            let tensor = make(path, &entry.name, &raw, entry.dtype, &entry.shape, to, &options.device)?;
            tensors.push((entry.name.clone(), Held::Ready(Weight::Dense(tensor))));
        }
    }
    Ok(FileTensors {
        tensors,
        metadata: header.metadata,
        dtype,
    })
}

/// `len` bytes at `at` into `raw`.
fn read_raw(path: &Path, file: &mut File, at: u64, len: u64, raw: &mut Vec<u8>) -> Result<()> {
    raw.resize(len as usize, 0);
    file.seek(SeekFrom::Start(at)).map_err(|e| Error::io(path, e))?;
    file.read_exact(raw).map_err(|e| Error::io(path, e))
}

/// A tensor of the file's `dtype` from its bytes, a floating point one converted to `to`, on `device`.
fn make(
    path: &Path,
    name: &str,
    raw: &[u8],
    dtype: DType,
    shape: &[usize],
    to: DType,
    device: &Device,
) -> Result<Tensor> {
    let fail = |e: crate::tensor::Error| Error::format(path, format!("tensor '{name}': {e}"));
    // a dtype the device does not compute in (bf16 on NVIDIA's Vulkan) is read on the engine's CPU, converted there and
    // moved
    let staged = !device.supports_dtype(dtype);
    let host;
    let made_on = if staged {
        host = device.host();
        &host
    } else {
        device
    };
    let tensor = Tensor::from_raw_buffer(raw, dtype, shape, made_on).map_err(fail)?;
    let tensor = if dtype.is_float() && dtype != to {
        tensor.to_dtype(to).map_err(fail)?
    } else {
        tensor
    };
    if staged {
        tensor.to_device(device).map_err(fail)
    } else {
        Ok(tensor)
    }
}

/// A file a quantizing load reads its tensors from, as it was when loaded.
#[derive(Debug)]
struct Source {
    path: PathBuf,
    data_start: u64,
    size: u64,
    modified: Option<SystemTime>,
}

impl Source {
    /// The file, refused when its size or modified time is not the load's: its bytes are no longer those the header
    /// described.
    fn open(&self) -> Result<File> {
        let file = File::open(&self.path).map_err(|e| Error::io(&self.path, e))?;
        let meta = file.metadata().map_err(|e| Error::io(&self.path, e))?;
        if meta.len() != self.size || meta.modified().ok() != self.modified {
            return Err(Error::format(
                &self.path,
                "the file changed since it was loaded; its tensors are read again with a new load",
            ));
        }
        Ok(file)
    }
}

/// What a lazy tensor keeps once read.
#[derive(Debug, Default)]
struct Kept {
    /// Dense copies, one per dtype asked (the load's for `get`; the file's for an embedding held at it).
    dense: Vec<Tensor>,
    /// The quantized linear weight, once `matmul` took it.
    quantized: Option<Arc<QTensor>>,
}

/// A quantizing load's tensor, read from its file at its first use.
#[derive(Debug)]
pub(super) struct Lazy {
    source: Arc<Source>,
    name: String,
    dtype: DType,
    shape: Vec<usize>,
    start: u64,
    end: u64,
    kept: Mutex<Kept>,
}

impl Lazy {
    /// The file's dtype.
    pub fn dtype(&self) -> DType {
        self.dtype
    }

    pub fn shape(&self) -> &[usize] {
        &self.shape
    }

    fn kept(&self) -> std::sync::MutexGuard<'_, Kept> {
        self.kept.lock().unwrap_or_else(PoisonError::into_inner)
    }

    fn read(&self, to: DType, device: &Device) -> Result<Tensor> {
        let path = &self.source.path;
        let mut file = self.source.open()?;
        let mut raw = Vec::new();
        read_raw(
            path,
            &mut file,
            self.source.data_start + self.start,
            self.end - self.start,
            &mut raw,
        )?;
        make(path, &self.name, &raw, self.dtype, &self.shape, to, device)
    }

    /// The tensor dense at `to` (an integer one as it is), read at the first call for that dtype and kept.
    pub fn dense(&self, to: DType, device: &Device) -> Result<Tensor> {
        let to = if self.dtype.is_float() { to } else { self.dtype };
        let mut kept = self.kept();
        if let Some(t) = kept.dense.iter().find(|t| t.dtype() == to) {
            return Ok(t.clone());
        }
        let t = self.read(to, device)?;
        kept.dense.push(t.clone());
        Ok(t)
    }

    /// The dense copies held now, reading nothing.
    pub fn dense_now(&self) -> Vec<Tensor> {
        self.kept().dense.clone()
    }

    /// The weight quantized to `ggml`, made at the first call from the file's bytes (or from a dense copy already
    /// held), one tensor in f32 at a time, and kept; `None` for a tensor that is not a float matrix whose rows are whole
    /// blocks.
    pub fn quantized(&self, ggml: GgmlDType) -> Result<Option<Arc<QTensor>>> {
        if self.shape.len() != 2 || !self.dtype.is_float() || !self.shape[1].is_multiple_of(ggml.block_size()) {
            return Ok(None);
        }
        let mut kept = self.kept();
        if let Some(q) = &kept.quantized {
            return Ok(Some(Arc::clone(q)));
        }
        let f32 = match kept.dense.first() {
            Some(t) => t
                .to_dtype(DType::F32)
                .map_err(|e| Error::format(&self.source.path, format!("tensor '{}': {e}", self.name)))?,
            None => self.read(DType::F32, &Device::Cpu)?,
        };
        let fail = |e: candle_core::Error| Error::op(&format!("quantize {}", self.name), &[], e);
        let c = f32.as_candle().ok_or_else(|| {
            Error::invalid(
                "quantize",
                format!("{}: a quantized weight is candle's, and this tensor is not", self.name),
            )
        })?;
        let q = Arc::new(QTensor::quantize(c, ggml).map_err(fail)?);
        kept.quantized = Some(Arc::clone(&q));
        Ok(Some(q))
    }

    /// The quantized weight when that is all that is held.
    pub fn quantized_only(&self) -> Option<Arc<QTensor>> {
        let kept = self.kept();
        match &kept.quantized {
            Some(q) if kept.dense.is_empty() => Some(Arc::clone(q)),
            _ => None,
        }
    }

    pub fn is_quantized(&self) -> bool {
        self.kept().quantized.is_some()
    }

    /// The bytes held now.
    pub fn size_in_bytes(&self) -> usize {
        let kept = self.kept();
        let dense: usize = kept
            .dense
            .iter()
            .map(|t| t.elem_count() * t.dtype().size_in_bytes())
            .sum();
        dense + kept.quantized.as_ref().map_or(0, |q| q.storage_size_in_bytes())
    }
}
