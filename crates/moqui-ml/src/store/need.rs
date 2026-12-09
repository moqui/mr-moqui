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

//! What a model needs in memory (plans/Machine-Learning.md §2.1.4, admission; §2.1.1, Precision): its weights at the
//! dtype they run in, plus the working memory its catalog entry gives. On a CPU candle computes in f32, so a bf16
//! checkpoint takes twice its file's size; a GGUF's quantized tensors stay as they are. With `quantize` on a CPU the
//! linear weights are held only at q8_0 (1.0625 bytes a weight) and the embedding tables at the file's dtype (the
//! framework's scripts hold them so), the rest at the load's. A safetensors file's header gives each tensor's dtype
//! and shape, so the figure is exact once the files are there (an upper bound with `quantize`: a tensor no script reads
//! is counted too); before a download it is the files' sizes, and marked as an estimate.

use std::collections::BTreeSet;
use std::fs::File;
use std::io::Read;
use std::path::{Path, PathBuf};

use serde::Serialize;

use super::{io_error, Store, StoreError};
use crate::catalog::{extension, CatalogEntry};

/// A model's memory need.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, Serialize)]
pub struct Need {
    /// The weights at the dtype they run in.
    pub weights_bytes: u64,
    /// The working memory beyond the weights (key/value caches, activations).
    pub working_bytes: u64,
    /// False when a weight file is not there yet, and its size stands in.
    pub exact: bool,
}

impl Need {
    pub fn total(&self) -> u64 {
        self.weights_bytes.saturating_add(self.working_bytes)
    }
}

/// The largest safetensors header read (the format itself caps it at 100 MB).
const MAX_HEADER: u64 = 100 * 1024 * 1024;

/// The bytes the weights of `path` take at `dtype` (`f32`, `f16`, `bf16`; `None` is f32 on a CPU and the file's own
/// on a GPU): a `.safetensors` file by its header, a `*.safetensors.index.json` by its shards beside it, a `.gguf`
/// by its size.
pub fn weight_bytes(path: &Path, dtype: Option<&str>, cpu: bool) -> Result<u64, StoreError> {
    weight_bytes_with(path, dtype, cpu, false)
}

/// [`weight_bytes`], with `quantize` (q8_0, on a CPU only): a float matrix whose rows are whole blocks of 32 at 1.0625
/// bytes a weight, one named as an embedding at the file's dtype.
pub fn weight_bytes_with(path: &Path, dtype: Option<&str>, cpu: bool, quantize: bool) -> Result<u64, StoreError> {
    let quantize = quantize && cpu;
    match extension(&path.to_string_lossy()).as_str() {
        "safetensors" => safetensors_bytes(path, dtype, cpu, quantize),
        "json" => {
            let text = std::fs::read_to_string(path).map_err(io_error(path))?;
            let index: serde_json::Value = serde_json::from_str(&text).map_err(|e| bad(path, e))?;
            let shards: BTreeSet<&str> = index
                .get("weight_map")
                .and_then(serde_json::Value::as_object)
                .ok_or_else(|| bad(path, "no weight_map"))?
                .values()
                .filter_map(serde_json::Value::as_str)
                .collect();
            let dir = path.parent().unwrap_or(Path::new("."));
            let mut total = 0;
            for shard in shards {
                crate::catalog::check_relative_path(shard).map_err(|e| bad(path, format!("shard {shard}: {e}")))?;
                total = u64::saturating_add(total, safetensors_bytes(&dir.join(shard), dtype, cpu, quantize)?);
            }
            Ok(total)
        }
        _ => Ok(std::fs::metadata(path).map_err(io_error(path))?.len()),
    }
}

fn bad(path: &Path, message: impl std::fmt::Display) -> StoreError {
    StoreError::NoModel {
        path: path.to_path_buf(),
        message: format!("not a weight file: {message}"),
    }
}

fn safetensors_bytes(path: &Path, dtype: Option<&str>, cpu: bool, quantize: bool) -> Result<u64, StoreError> {
    let mut file = File::open(path).map_err(io_error(path))?;
    let mut len = [0u8; 8];
    file.read_exact(&mut len).map_err(io_error(path))?;
    let len = u64::from_le_bytes(len);
    if len > MAX_HEADER {
        return Err(bad(path, format!("a header of {len} bytes")));
    }
    let mut header = vec![0u8; usize::try_from(len).map_err(|e| bad(path, e))?];
    file.read_exact(&mut header).map_err(io_error(path))?;
    let header: serde_json::Value = serde_json::from_slice(&header).map_err(|e| bad(path, e))?;
    let tensors = header
        .as_object()
        .ok_or_else(|| bad(path, "the header is not an object"))?;
    let target = match dtype {
        Some("f16" | "bf16") => Some(2),
        Some(_) => Some(4),
        None if cpu => Some(4),
        None => None,
    };
    let mut total = 0u64;
    for (name, tensor) in tensors {
        if name == "__metadata__" {
            continue;
        }
        let kind = tensor.get("dtype").and_then(serde_json::Value::as_str).unwrap_or("");
        let shape = tensor
            .get("shape")
            .and_then(serde_json::Value::as_array)
            .ok_or_else(|| bad(path, format!("{name} has no shape")))?;
        let numel: u64 = shape
            .iter()
            .try_fold(1u64, |n, d| n.checked_mul(d.as_u64()?))
            .ok_or_else(|| bad(path, format!("{name} has a shape too large to be real")))?;
        let (own, float) = match kind {
            "F64" | "I64" | "U64" => (8, kind == "F64"),
            "F32" | "I32" | "U32" => (4, kind == "F32"),
            "F16" | "BF16" | "I16" | "U16" => (2, kind.starts_with('F') || kind == "BF16"),
            _ => (1, kind.starts_with("F8")),
        };
        let matrix = shape.len() == 2 && shape[1].as_u64().is_some_and(|d| d % 32 == 0);
        if quantize && float && matrix {
            let bytes = if name.contains("embed") {
                numel.saturating_mul(own)
            } else {
                // q8_0: 34 bytes a block of 32
                numel / 32 * 34
            };
            total = total.saturating_add(bytes);
            continue;
        }
        let size = match target {
            Some(target) if float => target,
            _ => own,
        };
        total = total.saturating_add(numel.saturating_mul(size));
    }
    Ok(total)
}

impl Store {
    /// What catalog model `entry` needs, by its weight files as they are in the store (their catalog sizes for those
    /// not fetched yet) at its `dtype`, plus its working memory.
    pub fn need(&self, entry: &CatalogEntry, cpu: bool) -> Need {
        let mut need = Need {
            weights_bytes: 0,
            working_bytes: entry.working_bytes,
            exact: true,
        };
        let quantize = entry.settings.get("quantize").is_some_and(|q| q.is_string());
        for file in entry.weight_files() {
            let measured = self
                .file_path(&entry.id, &file.path)
                .ok()
                .filter(|p| std::fs::metadata(p).is_ok_and(|m| m.len() == file.size))
                .and_then(|p| weight_bytes_with(&p, entry.dtype.as_deref(), cpu, quantize).ok());
            match measured {
                Some(bytes) => need.weights_bytes = need.weights_bytes.saturating_add(bytes),
                None => {
                    need.weights_bytes = need.weights_bytes.saturating_add(file.size);
                    need.exact = false;
                }
            }
        }
        need
    }
}

/// What a model added by hand needs: its weight files at `dtype`, plus `working_bytes`.
pub fn need_of_files(
    files: &[PathBuf],
    dtype: Option<&str>,
    cpu: bool,
    working_bytes: u64,
) -> Result<Need, StoreError> {
    need_of_files_with(files, dtype, cpu, false, working_bytes)
}

/// [`need_of_files`], with `quantize` as [`weight_bytes_with`] takes it.
pub fn need_of_files_with(
    files: &[PathBuf],
    dtype: Option<&str>,
    cpu: bool,
    quantize: bool,
    working_bytes: u64,
) -> Result<Need, StoreError> {
    let mut weights_bytes = 0;
    for file in files {
        weights_bytes = u64::saturating_add(weights_bytes, weight_bytes_with(file, dtype, cpu, quantize)?);
    }
    Ok(Need {
        weights_bytes,
        working_bytes,
        exact: true,
    })
}
