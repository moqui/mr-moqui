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

//! The GGUF reader (plans/archive/Machine-Learning.md §2.1.1, quantized matrix multiplies): candle's own GGUF loader,
//! with the file's metadata kept. Block-quantized tensors (the k-quants among them) stay quantized for `QMatMul`; f32,
//! f16 and bf16 tensors are dense, at the load's dtype. The reader is candle's (a candle escape,
//! plans/archive/ML-Burn-Engine.md §2, Weights): its tensors are made on candle and kept as facade tensors. A llama,
//! Qwen2 or Qwen3 file's tensors are then named as transformers names them (hf.rs).
//!
//! On the CPU the file is mapped, not read ([`map`], plans/Candle-Upstream.md B): a quantized tensor borrows its blocks
//! from the map, so they are the file's pages in the page cache, read at their first use, rather than a second copy in
//! the process's own memory. A GPU's tensors are read from the file and uploaded, so no map holds their pages in the
//! process once they are there. Mapping is off with `ml@map-weights` false ([`set_map_weights`]) and on a system other
//! than Unix (on Windows a mapped file cannot be replaced or removed, which the store does to a loaded model's files),
//! and a file that cannot be mapped (a filesystem that refuses it) is read instead.

use std::collections::BTreeMap;
use std::fs::File;
use std::io::{Read, Seek, SeekFrom};
use std::path::Path;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::Arc;

use memmap2::Mmap;

use candle_core::quantized::gguf_file::{Content, TensorInfo, Value};
use candle_core::quantized::{GgmlDType, QTensor};

use crate::tensor::{DType, Tensor};

use super::{target_dtype, LoadOptions, Weight};
use crate::error::{Error, Result};

type Tensors = BTreeMap<String, Weight>;
type Metadata = BTreeMap<String, Value>;

/// Reads every tensor and the metadata of one GGUF file; the dtype is the one dense tensors were loaded at.
pub(super) fn read(path: &Path, options: &LoadOptions) -> Result<GgufRead> {
    let device = options.device.as_candle().unwrap_or(&candle_core::Device::Cpu);
    let (content, mut source) = Source::open(path, device)?;
    // What quantized tensors dequantize to (in StateDict::get).
    let dtype = options.dtype.unwrap_or(DType::F32);
    let mut tensors = BTreeMap::new();
    for (name, info) in &content.tensor_infos {
        let fail = |e: candle_core::Error| Error::format(path, format!("tensor '{name}': {e}"));
        let q = source.read(info, content.tensor_data_offset, device).map_err(fail)?;
        let file_dtype = match q.dtype() {
            GgmlDType::F32 => Some(DType::F32),
            GgmlDType::F16 => Some(DType::F16),
            GgmlDType::BF16 => Some(DType::BF16),
            _ => None,
        };
        let weight = match file_dtype {
            Some(file_dtype) => {
                // f32 out of the dequantize, then the tensor's own target: f32 on the CPU, its file's dtype on a GPU
                // when none is asked.
                let to = target_dtype(options.dtype, file_dtype, &options.device);
                let t = q.dequantize(device).map_err(fail)?;
                let t = if t.dtype() == to.to_candle() {
                    t
                } else {
                    t.to_dtype(to.to_candle()).map_err(fail)?
                };
                Weight::Dense(Tensor::from_candle(t).map_err(|e| Error::format(path, format!("tensor '{name}': {e}")))?)
            }
            None => Weight::Quantized(Arc::new(q)),
        };
        tensors.insert(name.clone(), weight);
    }
    let meta: Metadata = content.metadata.into_iter().collect();
    // the known decoder architectures by transformers' names, llama's Q and K unpermuted (hf.rs)
    let (tensors, aliases) = super::hf::rename(tensors, &meta).map_err(|e| Error::format(path, e))?;
    Ok(GgufRead {
        tensors,
        meta,
        dtype,
        aliases,
    })
}

/// `ml@map-weights`: whether a GGUF's CPU tensors are mapped, set once from the engine's settings (one engine a process).
static MAP_WEIGHTS: AtomicBool = AtomicBool::new(true);

/// Sets `ml@map-weights` for this process's loads ([`MAP_WEIGHTS`]).
pub fn set_map_weights(on: bool) {
    MAP_WEIGHTS.store(on, Ordering::Relaxed);
}

/// Whether a load on the CPU maps its GGUF: `ml@map-weights`, on Unix alone.
pub(crate) fn maps_weights() -> bool {
    cfg!(unix) && MAP_WEIGHTS.load(Ordering::Relaxed)
}

/// `path` mapped for its CPU tensors with its header ([`map`]), or `None` when mapping is off ([`maps_weights`]) or the
/// file does not map (logged): the caller reads it instead.
pub(crate) fn map_for_cpu(path: &Path) -> Option<(Content, Arc<Mmap>)> {
    if !maps_weights() {
        return None;
    }
    match map(path) {
        Ok(mapped) => Some(mapped),
        Err(error) => {
            tracing::warn!("{} is read rather than mapped: {error}", path.display());
            None
        }
    }
}

/// The bytes of the quantized tensors of the GGUF at `path`: what a load on the CPU leaves mapped ([`map_for_cpu`]),
/// while its f32, f16 and bf16 tensors are dequantized into the process's own memory. Read from its tensor table with
/// the metadata passed over (moqui-ml-meta's reader). `None` when the header does not read.
pub(crate) fn quantized_bytes(path: &Path) -> Option<u64> {
    moqui_ml_meta::store::gguf::quantized_bytes(path)
}

/// The GGUF file at `path` mapped read-only, with its header read: [`Content::tensor_mapped`] lends a CPU tensor its
/// blocks from the map, which the tensor keeps alive, and uploads a GPU's from it.
pub(crate) fn map(path: &Path) -> Result<(Content, Arc<Mmap>)> {
    // SAFETY: a mapped file must not be truncated or written in place while a tensor from it lives (a page past a
    // truncated end faults with SIGBUS). The store never does: a download is written beside the file and renamed into
    // place, Verify and Remove unlink, and a map keeps the old file through both (moqui-ml-meta's store). A model added
    // from disk is the admin's own file, as a database's files are; overwritten in place while loaded, it can take the
    // process down, which on a server is the helper's alone (docs/ai/Built-In-Models.md, The helper process).
    unsafe { Content::from_mmap(path) }.map_err(|e| Error::format(path, e))
}

/// Where a GGUF file's tensors are read from: its map for tensors on the CPU, which borrow their blocks from it, or the
/// file for a GPU's, read and uploaded (read through a map, their pages would stay mapped in the process).
enum Source {
    Mapped(Arc<Mmap>),
    Read(File),
}

impl Source {
    /// The file at `path` and its header, mapped when `device` is the CPU and mapping is on ([`map_for_cpu`]).
    fn open(path: &Path, device: &candle_core::Device) -> Result<(Content, Source)> {
        if let Some((content, map)) = device.is_cpu().then(|| map_for_cpu(path)).flatten() {
            return Ok((content, Source::Mapped(map)));
        }
        let mut file = File::open(path).map_err(|e| Error::io(path, e))?;
        let content = Content::read(&mut file).map_err(|e| Error::format(path, e))?;
        Ok((content, Source::Read(file)))
    }

    /// The tensor `info` (its data at `offset` in the file) on `device`: borrowed from the map on the CPU.
    fn read(&mut self, info: &TensorInfo, offset: u64, device: &candle_core::Device) -> candle_core::Result<QTensor> {
        match self {
            Source::Mapped(map) => info.read_mapped(map, offset, device),
            Source::Read(file) => info.read(file, offset, device),
        }
    }
}

/// What [`read`] gives: the tensors (by transformers' names for a known architecture), the metadata, the dtype dense
/// tensors were loaded at, and the GGUF's own names of renamed tensors.
pub(super) struct GgufRead {
    pub tensors: Tensors,
    pub meta: Metadata,
    pub dtype: DType,
    pub aliases: BTreeMap<String, String>,
}

/// The bytes of a GGUF file before its tensor data (magic, metadata and tensor table), for its identity.
pub(super) fn header_bytes(path: &Path, file: &mut File) -> Result<Vec<u8>> {
    let content = Content::read(file).map_err(|e| Error::format(path, e))?;
    let mut bytes = vec![0u8; content.tensor_data_offset as usize];
    file.seek(SeekFrom::Start(0)).map_err(|e| Error::io(path, e))?;
    file.read_exact(&mut bytes).map_err(|e| Error::io(path, e))?;
    Ok(bytes)
}

/// A GGUF metadata value as JSON.
pub(crate) fn value_to_json(value: &Value) -> serde_json::Value {
    use serde_json::Value as J;
    match value {
        Value::U8(v) => J::from(*v),
        Value::I8(v) => J::from(*v),
        Value::U16(v) => J::from(*v),
        Value::I16(v) => J::from(*v),
        Value::U32(v) => J::from(*v),
        Value::I32(v) => J::from(*v),
        Value::U64(v) => J::from(*v),
        Value::I64(v) => J::from(*v),
        Value::F32(v) => serde_json::Number::from_f64(f64::from(*v)).map_or(J::Null, J::Number),
        Value::F64(v) => serde_json::Number::from_f64(*v).map_or(J::Null, J::Number),
        Value::Bool(v) => J::Bool(*v),
        Value::String(v) => J::String(v.clone()),
        Value::Array(v) => J::Array(v.iter().map(value_to_json).collect()),
    }
}
