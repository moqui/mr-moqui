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

//! What a model needs in memory (plans/archive/Machine-Learning.md §2.1.4, admission; §2.1.1, Precision): its weights
//! at the dtype they run in, plus the working memory its catalog entry gives. On a CPU (candle's or Burn's) floating
//! point weights are held at f32, so a bf16 checkpoint takes twice its file's size; a GGUF's quantized tensors stay as
//! they are. With `quantize` on candle's CPU, the only place a load quantizes, the figure follows what the framework's
//! scripts hold: a linear weight at q8_0 (1.0625 bytes a weight), a token or codec table (`embed_tokens`,
//! `…_embedding`, `…_embedding.<n>`, which `nn.Embedding(…, {hold: 'file'})` holds) at the file's dtype, a table that is
//! also the output head (an `embed_tokens` with no `lm_head` beside it) at both, and the rest at the load's. A catalog
//! file's `only` counts the tensors under it and its `quantize: false` counts it dense, as its script loads it. A
//! safetensors file's header gives each tensor's dtype and shape, so the figure is measured once the files are there
//! (a tensor no script reads is counted too, and a script that holds its tensors otherwise is not seen); before a
//! download it is the files' sizes, and marked as an estimate.
//!
//! On a GPU (plans/archive/ML-Helper.md H-6) a file counts at the dtype its script loads it at there ([`LoadOn`]): the
//! model's dtype through the file's rules (`FileLoad::dtype_for`: Qwen3-TTS's f16 at f32, and with none asked f32 on
//! Burn's CUDA), else the file's own, or f32 for a bf16 file on a GPU that does not compute in bf16 (NVIDIA's Vulkan).
//! A GGUF counts at its size, which is what candle's CUDA holds; Burn dequantizes one at load, which this does not see.

use std::collections::BTreeSet;
use std::fs::File;
use std::io::Read;
use std::path::{Path, PathBuf};

use serde::{Deserialize, Serialize};

use super::{io_error, Store, StoreError};
use crate::catalog::{extension, CatalogEntry, FileLoad};

/// Where a model's weights are held, which decides what they take. Which one a device is needs the device opened:
/// `moqui_ml::store::need::held_on` and `held_on_device`.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "kebab-case")]
pub enum HeldOn {
    /// candle's CPU: floating point at f32, and with `quantize` linear weights at 8 bits.
    CandleCpu,
    /// Another engine's CPU (Burn's Flex): floating point at f32, every weight dense.
    Cpu,
    /// A GPU: floating point at the dtype asked, or the file's own.
    Gpu,
}

/// Where a load runs, as its memory need sees it: where the weights are held, the device's class for the files' dtype
/// rules (`catalog::DEVICE_CLASSES`; `None` where it is not known), and whether the device computes in bf16.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct LoadOn<'a> {
    pub held: HeldOn,
    pub class: Option<&'a str>,
    pub bf16: bool,
}

impl From<HeldOn> for LoadOn<'static> {
    /// A CPU's class is its engine's; a GPU's is not known, and taken to compute in bf16.
    fn from(held: HeldOn) -> LoadOn<'static> {
        LoadOn {
            held,
            class: match held {
                HeldOn::CandleCpu => Some("cpu"),
                HeldOn::Cpu => Some("burn-cpu"),
                HeldOn::Gpu => None,
            },
            bf16: true,
        }
    }
}

/// The device class of `kind` on `engine` (`candle` or `burn`) for the files' dtype rules and the entries'
/// `keeps_up_on`: `cpu`, `cuda`, `metal`, `vulkan`, `vulkan-integrated` (candle's Vulkan on an `integrated` GPU, or any
/// one not discrete), `burn-cpu`, `burn-cuda`, `burn-vulkan` or `burn-metal`; `None` for `auto` (not opened yet).
pub fn device_class(engine: &str, kind: crate::device::DeviceKind, integrated: bool) -> Option<&'static str> {
    use crate::device::DeviceKind;
    let burn = engine == "burn";
    Some(match kind {
        DeviceKind::Cpu if burn => "burn-cpu",
        DeviceKind::Cpu => "cpu",
        DeviceKind::Cuda(_) if burn => "burn-cuda",
        DeviceKind::Cuda(_) => "cuda",
        DeviceKind::Metal(_) if burn => "burn-metal",
        DeviceKind::Metal(_) => "metal",
        DeviceKind::Vulkan(_) if burn => "burn-vulkan",
        DeviceKind::Vulkan(_) if integrated => "vulkan-integrated",
        DeviceKind::Vulkan(_) => "vulkan",
        DeviceKind::Auto => return None,
    })
}

impl HeldOn {
    /// The CPU, dense, or a GPU.
    pub fn of_cpu(cpu: bool) -> HeldOn {
        if cpu {
            HeldOn::Cpu
        } else {
            HeldOn::Gpu
        }
    }

    pub fn is_cpu(self) -> bool {
        self != HeldOn::Gpu
    }

    /// Whether a load's `quantize` quantizes here (weights::load quantizes on candle's CPU only).
    pub fn quantizes(self) -> bool {
        self == HeldOn::CandleCpu
    }
}

/// A model's memory need.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, Serialize, Deserialize)]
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
    weight_bytes_with(path, dtype, HeldOn::of_cpu(cpu), false, &FileLoad::default())
}

/// [`weight_bytes`] held `on`, loaded as `load` says, with the model's `quantize` (q8_0) where it quantizes (candle's
/// CPU, a file not loaded dense): a float matrix whose rows are whole blocks of 32 at 1.0625 bytes a weight, a table
/// at the file's dtype (the module doc).
pub fn weight_bytes_with(
    path: &Path,
    dtype: Option<&str>,
    on: HeldOn,
    quantize: bool,
    load: &FileLoad,
) -> Result<u64, StoreError> {
    weight_bytes_on(path, dtype, on.into(), quantize, load)
}

/// [`weight_bytes_with`] on the device `on` describes: the file at the dtype its rules give there (`dtype` the model's).
pub fn weight_bytes_on(
    path: &Path,
    dtype: Option<&str>,
    on: LoadOn<'_>,
    quantize: bool,
    load: &FileLoad,
) -> Result<u64, StoreError> {
    let cpu = on.held.is_cpu();
    let quantize = quantize && load.quantize && on.held.quantizes();
    let only = load.only.as_deref();
    let dtype = load.dtype_for(dtype, on.class);
    let dtype = dtype.as_deref();
    let target = Target {
        dtype,
        cpu,
        bf16: on.bf16,
    };
    match extension(&path.to_string_lossy()).as_str() {
        "safetensors" => safetensors_bytes(path, target, quantize, only),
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
                total = u64::saturating_add(total, safetensors_bytes(&dir.join(shard), target, quantize, only)?);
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

/// Whether `name` is a table the framework's scripts hold at the file's dtype with `quantize`: a token or codec
/// embedding's weight (`embed_tokens`, `…_embedding`, `…_embedding.<n>`).
fn is_table(name: &str) -> bool {
    let Some(module) = name.strip_suffix(".weight") else {
        return false;
    };
    let module = match module.rsplit_once('.') {
        Some((parent, n)) if !n.is_empty() && n.bytes().all(|b| b.is_ascii_digit()) => parent,
        _ => module,
    };
    module.ends_with("embed_tokens") || module.ends_with("_embedding")
}

/// The output head a script makes of a token table with no `lm_head` beside it (transformer.js ties them): the
/// `lm_head.weight` that is not in `tensors`.
fn ties_head(name: &str, tensors: &serde_json::Map<String, serde_json::Value>) -> bool {
    let Some(root) = name.strip_suffix("embed_tokens.weight") else {
        return false;
    };
    let root = root.strip_suffix("model.").unwrap_or(root);
    !tensors.contains_key(&format!("{root}lm_head.weight"))
}

/// What a file's floating point tensors are held at: `dtype` asked (as the catalog names it), else f32 on a CPU, else
/// the file's own, or f32 for bf16 on a GPU without it.
#[derive(Clone, Copy)]
struct Target<'a> {
    dtype: Option<&'a str>,
    cpu: bool,
    bf16: bool,
}

fn safetensors_bytes(path: &Path, target: Target<'_>, quantize: bool, only: Option<&str>) -> Result<u64, StoreError> {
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
    let asked = match target.dtype {
        Some("f16" | "bf16") => Some(2),
        Some(_) => Some(4),
        None if target.cpu => Some(4),
        None => None,
    };
    let mut total = 0u64;
    for (name, tensor) in tensors {
        if name == "__metadata__" || only.is_some_and(|only| !name.starts_with(only)) {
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
            // q8_0: 34 bytes a block of 32
            let q8 = numel / 32 * 34;
            let bytes = match (is_table(name), ties_head(name, tensors)) {
                (true, true) => numel.saturating_mul(own).saturating_add(q8),
                (true, false) => numel.saturating_mul(own),
                (false, _) => q8,
            };
            total = total.saturating_add(bytes);
            continue;
        }
        let size = match asked {
            Some(asked) if float => asked,
            // a GPU that does not compute in bf16 loads a bf16 tensor at f32 (weights::target_dtype)
            None if kind == "BF16" && !target.bf16 => 4,
            _ => own,
        };
        total = total.saturating_add(numel.saturating_mul(size));
    }
    Ok(total)
}

impl Store {
    /// What catalog model `entry` needs held `on`, by its weight files as they are in the store (their catalog sizes for
    /// those not fetched yet) at its `dtype`, plus its working memory.
    pub fn need(&self, entry: &CatalogEntry, on: HeldOn) -> Need {
        self.need_on(entry, on.into())
    }

    /// [`Store::need`] on the device `on` describes, each file at the dtype its rules give there.
    pub fn need_on(&self, entry: &CatalogEntry, on: LoadOn<'_>) -> Need {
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
                .and_then(|p| weight_bytes_on(&p, entry.dtype.as_deref(), on, quantize, &file.load).ok());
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
    let files: Vec<(PathBuf, FileLoad)> = files.iter().map(|f| (f.clone(), FileLoad::default())).collect();
    need_of_files_with(&files, dtype, HeldOn::of_cpu(cpu), false, working_bytes)
}

/// [`need_of_files`] held `on`, each file loaded as its [`FileLoad`] says, with `quantize` as [`weight_bytes_with`]
/// takes it.
pub fn need_of_files_with(
    files: &[(PathBuf, FileLoad)],
    dtype: Option<&str>,
    on: HeldOn,
    quantize: bool,
    working_bytes: u64,
) -> Result<Need, StoreError> {
    need_of_files_on(files, dtype, on.into(), quantize, working_bytes)
}

/// [`need_of_files_with`] on the device `on` describes, each file at the dtype its rules give there.
pub fn need_of_files_on(
    files: &[(PathBuf, FileLoad)],
    dtype: Option<&str>,
    on: LoadOn<'_>,
    quantize: bool,
    working_bytes: u64,
) -> Result<Need, StoreError> {
    let mut weights_bytes = 0;
    for (file, load) in files {
        weights_bytes = u64::saturating_add(weights_bytes, weight_bytes_on(file, dtype, on, quantize, load)?);
    }
    Ok(Need {
        weights_bytes,
        working_bytes,
        exact: true,
    })
}
