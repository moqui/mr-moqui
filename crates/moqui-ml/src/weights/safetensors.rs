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

//! The safetensors reader (plans/archive/Machine-Learning.md §2.1.2, Weights): the header is read and checked, then each tensor's
//! bytes are read from the file on their own, so a load needs no memory map and holds at most one tensor's raw bytes
//! beside the converted ones. A quantizing load reads none up front: each tensor is a [`Lazy`], read at its first use
//! from the file the header was read from, kept open (a [`Source`]), and kept dense, or for a linear weight quantized
//! from those bytes a few rows at a time with only the quantized copy kept. A sharded checkpoint's
//! `model.safetensors.index.json` names its shards.

use std::collections::BTreeMap;
use std::fs::File;
use std::io::{Read, Seek, SeekFrom};
use std::path::{Component, Path, PathBuf};
use std::sync::{Arc, Mutex, PoisonError};
use std::time::SystemTime;

use candle_core::quantized::k_quants::{BlockQ4K, BlockQ8_0};
use candle_core::quantized::{GgmlType, QStorage, QTensor};
use rayon::prelude::*;

use crate::tensor::{DType, Device, Tensor};

use super::{has_ext, target_dtype, Held, LoadOptions, Quantize, Weight};
use crate::error::{Error, Result};

/// A header larger than this is refused (safetensors' own limit).
const MAX_HEADER: u64 = 100_000_000;

/// About how many weights a quantizing read takes from the file at a time (4 MB in f32): the most it holds beside the
/// quantized copy it fills.
#[cfg(not(test))]
const QUANTIZE_CHUNK: usize = 1 << 20;
/// A few rows at a time in the tests, so their small matrices are read in several chunks.
#[cfg(test)]
const QUANTIZE_CHUNK: usize = 256;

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

impl Header {
    /// Its tensors' names, dtypes and shapes.
    pub fn tensors(&self) -> impl Iterator<Item = (&str, DType, &[usize])> {
        self.entries
            .iter()
            .map(|e| (e.name.as_str(), e.dtype, e.shape.as_slice()))
    }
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
            file,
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
    let tensor = from_bytes(path, name, raw, dtype, shape, device)?;
    convert(path, name, tensor, to, device)
}

/// A tensor of the file's `dtype` from its bytes, on `device`, or on the engine's CPU when `device` does not compute in
/// the dtype (bf16 on NVIDIA's Vulkan): [`convert`] converts it there and moves it.
fn from_bytes(path: &Path, name: &str, raw: &[u8], dtype: DType, shape: &[usize], device: &Device) -> Result<Tensor> {
    let fail = |e: crate::tensor::Error| Error::format(path, format!("tensor '{name}': {e}"));
    if device.supports_dtype(dtype) {
        Tensor::from_raw_buffer(raw, dtype, shape, device).map_err(fail)
    } else {
        Tensor::from_raw_buffer(raw, dtype, shape, &device.host()).map_err(fail)
    }
}

/// A tensor [`from_bytes`] made, a floating point one converted to `to`, on `device`.
fn convert(path: &Path, name: &str, tensor: Tensor, to: DType, device: &Device) -> Result<Tensor> {
    let fail = |e: crate::tensor::Error| Error::format(path, format!("tensor '{name}': {e}"));
    let dtype = tensor.dtype();
    let tensor = if dtype.is_float() && dtype != to {
        tensor.to_dtype(to).map_err(fail)?
    } else {
        tensor
    };
    if tensor.on_device(device) {
        Ok(tensor)
    } else {
        tensor.to_device(device).map_err(fail)
    }
}

/// A file a quantizing load reads its tensors from: the one its header was read from, kept open, so its path is never
/// resolved again (a file put in its place by a rename, or a path that leads elsewhere since, is not read) and a file
/// deleted since still reads. A change in place shows in its size or modified time, and refuses what is not read yet.
#[derive(Debug)]
struct Source {
    path: PathBuf,
    file: File,
    data_start: u64,
    size: u64,
    modified: Option<SystemTime>,
}

impl Source {
    /// Refuses when the file's size or modified time is not the load's: its bytes are no longer those the header
    /// described.
    fn check(&self) -> Result<()> {
        let meta = self.file.metadata().map_err(|e| Error::io(&self.path, e))?;
        if meta.len() != self.size || meta.modified().ok() != self.modified {
            return Err(Error::format(
                &self.path,
                "the file changed since it was loaded; its tensors are read again with a new load",
            ));
        }
        Ok(())
    }

    /// `buf.len()` bytes at `at` of the data (after the header), without moving a cursor another reader shares.
    fn read_at(&self, at: u64, buf: &mut [u8]) -> Result<()> {
        read_exact_at(&self.file, buf, self.data_start + at).map_err(|e| Error::io(&self.path, e))
    }
}

#[cfg(unix)]
fn read_exact_at(file: &File, buf: &mut [u8], at: u64) -> std::io::Result<()> {
    std::os::unix::fs::FileExt::read_exact_at(file, buf, at)
}

#[cfg(windows)]
fn read_exact_at(file: &File, mut buf: &mut [u8], mut at: u64) -> std::io::Result<()> {
    while !buf.is_empty() {
        match std::os::windows::fs::FileExt::seek_read(file, buf, at) {
            Ok(0) => return Err(std::io::ErrorKind::UnexpectedEof.into()),
            Ok(n) => {
                buf = &mut buf[n..];
                at += n as u64;
            }
            Err(e) if e.kind() == std::io::ErrorKind::Interrupted => {}
            Err(e) => return Err(e),
        }
    }
    Ok(())
}

/// Elsewhere a shared cursor, moved under a lock.
#[cfg(not(any(unix, windows)))]
fn read_exact_at(file: &File, buf: &mut [u8], at: u64) -> std::io::Result<()> {
    static CURSOR: Mutex<()> = Mutex::new(());
    let _held = CURSOR.lock().unwrap_or_else(PoisonError::into_inner);
    let mut file = file;
    file.seek(SeekFrom::Start(at))?;
    file.read_exact(buf)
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

    /// The tensor read from its file, at `to` on `device`: its raw bytes are let go before it is converted.
    fn read(&self, to: DType, device: &Device) -> Result<Tensor> {
        let path = &self.source.path;
        self.source.check()?;
        let tensor = {
            let mut raw = vec![0u8; (self.end - self.start) as usize];
            self.source.read_at(self.start, &mut raw)?;
            from_bytes(path, &self.name, &raw, self.dtype, &self.shape, device)?
        };
        self.source.check()?;
        convert(path, &self.name, tensor, to, device)
    }

    /// `n` rows from row `at` of the file's matrix, in f32.
    fn read_rows(&self, at: usize, n: usize, raw: &mut Vec<u8>) -> Result<Vec<f32>> {
        let cols = self.shape[1];
        let size = self.dtype.size_in_bytes();
        raw.resize(n * cols * size, 0);
        self.source.read_at(self.start + (at * cols * size) as u64, raw)?;
        let fail = |e: crate::tensor::Error| Error::format(&self.source.path, format!("tensor '{}': {e}", self.name));
        Tensor::from_raw_buffer(raw, self.dtype, &[n * cols], &Device::Cpu)
            .and_then(|t| t.to_dtype(DType::F32))
            .and_then(|t| t.to_vec1())
            .map_err(fail)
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

    /// The tensor dense at `to` as `get` gives it: what [`Lazy::dense`] keeps, except that a weight held quantized is
    /// read again for the call and not kept (a layer's quantized copy is what the load holds of it). True when kept.
    pub fn get(&self, to: DType, device: &Device) -> Result<(Tensor, bool)> {
        let to = if self.dtype.is_float() { to } else { self.dtype };
        {
            let kept = self.kept();
            if let Some(t) = kept.dense.iter().find(|t| t.dtype() == to) {
                return Ok((t.clone(), true));
            }
            if kept.quantized.is_some() {
                drop(kept);
                return Ok((self.read(to, device)?, false));
            }
        }
        Ok((self.dense(to, device)?, true))
    }

    /// The dense copies held now, reading nothing.
    pub fn dense_now(&self) -> Vec<Tensor> {
        self.kept().dense.clone()
    }

    /// The weight quantized, made at the first call a few rows at a time, from the file's bytes (or from a dense copy
    /// already held), and kept; `None` for a tensor that is not a float matrix whose rows are whole blocks. The lock is
    /// held while it is made, so a second caller waits for it and shares it. For a GPU the blocks are made on the CPU and
    /// copied there.
    pub fn quantized(&self, quantize: Quantize, device: &Device) -> Result<Option<Arc<QTensor>>> {
        let &[rows, cols] = self.shape.as_slice() else {
            return Ok(None);
        };
        if !self.dtype.is_float() || !cols.is_multiple_of(quantize.ggml().block_size()) {
            return Ok(None);
        }
        let mut kept = self.kept();
        if let Some(q) = &kept.quantized {
            return Ok(Some(Arc::clone(q)));
        }
        let q = match kept.dense.first() {
            Some(t) => {
                let fail =
                    |e: crate::tensor::Error| Error::format(&self.source.path, format!("tensor '{}': {e}", self.name));
                quantize_rows(&self.name, quantize, rows, cols, |at, n| {
                    t.narrow(0, at, n)
                        .and_then(|t| t.to_dtype(DType::F32))
                        .and_then(|t| t.flatten_all())
                        .and_then(|t| t.to_vec1())
                        .map_err(fail)
                })?
            }
            None => {
                self.source.check()?;
                let mut raw = Vec::new();
                let q = quantize_rows(&self.name, quantize, rows, cols, |at, n| {
                    self.read_rows(at, n, &mut raw)
                })?;
                self.source.check()?;
                q
            }
        };
        let q = Arc::new(if device.is_cpu() { q } else { self.onto(&q, device)? });
        kept.quantized = Some(Arc::clone(&q));
        Ok(Some(q))
    }

    fn onto(&self, q: &QTensor, device: &Device) -> Result<QTensor> {
        let on = device.as_candle().unwrap_or(&candle_core::Device::Cpu);
        let on_device = || {
            let storage = QStorage::from_data(q.data()?, on, q.dtype())?;
            QTensor::new(storage, q.shape())
        };
        on_device().map_err(|e| Error::format(&self.source.path, format!("tensor '{}': {e}", self.name)))
    }

    pub fn is_quantized(&self) -> bool {
        self.kept().quantized.is_some()
    }

    /// The quantized weight, when one is held.
    pub fn quantized_now(&self) -> Option<Arc<QTensor>> {
        self.kept().quantized.clone()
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

/// A `(rows, cols)` matrix quantized a few rows at a time: `chunk(at, n)` gives rows `at..at + n` in f32, each turned into
/// its blocks in place, so only the blocks and one chunk are held (as [`QTensor::quantize`] makes each block, from the
/// same f32 values).
pub(super) fn quantize_rows(
    what: &str,
    quantize: Quantize,
    rows: usize,
    cols: usize,
    chunk: impl FnMut(usize, usize) -> Result<Vec<f32>>,
) -> Result<QTensor> {
    match quantize {
        Quantize::Q8_0 => blocks_of::<BlockQ8_0>(what, rows, cols, chunk),
        Quantize::Q4K => blocks_of::<BlockQ4K>(what, rows, cols, chunk),
    }
}

fn blocks_of<T: GgmlType + Send + Sync + 'static>(
    what: &str,
    rows: usize,
    cols: usize,
    mut chunk: impl FnMut(usize, usize) -> Result<Vec<f32>>,
) -> Result<QTensor> {
    let op = format!("quantize {what}");
    if !cols.is_multiple_of(T::BLCK_SIZE) {
        return Err(Error::invalid(
            &op,
            format!("{cols} columns are not whole blocks of {}", T::BLCK_SIZE),
        ));
    }
    let per_row = cols / T::BLCK_SIZE;
    let mut blocks = vec![T::zeros(); rows * per_row];
    let step = (QUANTIZE_CHUNK / cols.max(1)).max(1);
    let mut at = 0;
    while at < rows {
        let n = step.min(rows - at);
        let xs = chunk(at, n)?;
        if xs.len() != n * cols {
            return Err(Error::invalid(
                &op,
                format!("rows {at}..{} gave {} values", at + n, xs.len()),
            ));
        }
        blocks[at * per_row..(at + n) * per_row]
            .par_chunks_mut(per_row)
            .zip(xs.par_chunks(cols))
            .for_each(|(blocks, row)| T::from_float(row, blocks));
        at += n;
    }
    QTensor::new(QStorage::from_blocks(blocks), (rows, cols)).map_err(|e| Error::op(&op, &[], e))
}
