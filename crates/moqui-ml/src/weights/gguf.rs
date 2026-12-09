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
//! plans/ML-Burn-Engine.md §2, Weights): its tensors are made on candle and kept as facade tensors. On Burn, which has
//! no quantized multiply of GGUF's blocks, every tensor is read on candle's CPU and dequantized there at load (BE2: a
//! dequantized GGUF is the accepted trade), then made dense on the Burn device, all at one dtype: the load's, else f32
//! on the CPU, else bf16 or f16 where the GPU computes in it (half the bytes of f32; four times a file's 4-bit blocks).
//! A llama, Qwen2 or Qwen3 file's tensors are then named as transformers names them (hf.rs).

use std::collections::BTreeMap;
use std::fs::File;
use std::io::{Read, Seek, SeekFrom};
use std::path::Path;
use std::sync::Arc;

use candle_core::quantized::gguf_file::{Content, Value};
use candle_core::quantized::GgmlDType;

use crate::tensor::{DType, Tensor};

use super::{target_dtype, LoadOptions, Weight};
use crate::error::{Error, Result};

type Tensors = BTreeMap<String, Weight>;
type Metadata = BTreeMap<String, Value>;

/// Reads every tensor and the metadata of one GGUF file; the dtype is the one dense tensors were loaded at.
pub(super) fn read(path: &Path, options: &LoadOptions) -> Result<GgufRead> {
    let mut file = File::open(path).map_err(|e| Error::io(path, e))?;
    let content = Content::read(&mut file).map_err(|e| Error::format(path, e))?;
    // candle reads the file; on another engine's device on its CPU, each tensor then dequantized and moved, every
    // floating point one at one dtype (two half types would not meet in an operation)
    let elsewhere = options.device.as_candle().is_none();
    // What quantized tensors dequantize to (in StateDict::get on candle, at load elsewhere).
    let dtype = if elsewhere {
        dequantized_dtype(options.dtype, &options.device)
    } else {
        options.dtype.unwrap_or(DType::F32)
    };
    let mut tensors = BTreeMap::new();
    let device = options.device.as_candle().unwrap_or(&candle_core::Device::Cpu);
    for (name, info) in &content.tensor_infos {
        let fail = |e: candle_core::Error| Error::format(path, format!("tensor '{name}': {e}"));
        let q = info.read(&mut file, content.tensor_data_offset, device).map_err(fail)?;
        if elsewhere {
            let t = q
                .dequantize(device)
                .and_then(|t| t.to_dtype(dtype.to_candle()))
                .map_err(fail)?;
            let t = Tensor::from_candle(t)
                .and_then(|t| t.to_any_device(&options.device))
                .map_err(|e| Error::format(path, format!("tensor '{name}': {e}")))?;
            tensors.insert(name.clone(), Weight::Dense(t));
            continue;
        }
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

/// What [`read`] gives: the tensors (by transformers' names for a known architecture), the metadata, the dtype dense
/// tensors were loaded at, and the GGUF's own names of renamed tensors.
pub(super) struct GgufRead {
    pub tensors: Tensors,
    pub meta: Metadata,
    pub dtype: DType,
    pub aliases: BTreeMap<String, String>,
}

/// The dtype a block-quantized tensor dequantizes to on another engine than candle: the one asked for, else f32 on the
/// CPU, else bf16 or f16 where the GPU computes in it, else f32.
fn dequantized_dtype(asked: Option<DType>, device: &crate::tensor::Device) -> DType {
    if let Some(d) = asked {
        return d;
    }
    if device.is_cpu() {
        return DType::F32;
    }
    [DType::BF16, DType::F16]
        .into_iter()
        .find(|&d| device.supports_dtype(d))
        .unwrap_or(DType::F32)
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
