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
//! at the dtype they run in, plus the working memory its catalog entry gives. On the CPU floating point weights are
//! held at f32, so a bf16 checkpoint takes twice its file's size; a GGUF's quantized tensors stay as they are. With
//! `quantize` on the CPU, or `quantize_gpu` on a GPU ([`Quantized`]), the figure follows what the framework's scripts hold: a
//! linear weight at q8_0 (1.0625 bytes a weight) or q4_k (0.5625), a token or codec table (`embed_tokens`, `…_embedding`,
//! `…_embedding.<n>`, which `nn.Embedding(…, {hold: 'file'})` holds) at the file's dtype, a table that is also the
//! output head (an `embed_tokens` with no `lm_head` beside it) at both, and the rest at the load's. A catalog file's
//! `only` counts the tensors under it and its `quantize: false` counts it dense, as its script loads it. A safetensors
//! file's header gives each tensor's dtype and shape, so the figure is measured once the files are there (a tensor no
//! script reads is counted too, and a script that holds its tensors otherwise is not seen); before a download it is the
//! files' sizes, and marked as an estimate.
//!
//! On a GPU (plans/archive/ML-Helper.md H-6) a file counts at the dtype its script loads it at there ([`LoadOn`]): the
//! model's dtype through the file's rules (`FileLoad::dtype_for`: Qwen3-TTS's f16 at f32), else the file's own, or f32
//! for a bf16 file on a GPU that does not compute in bf16 (NVIDIA's Vulkan). A GGUF counts at its size, which is what
//! candle's CUDA holds. A file whose `device_setting` names a setting that says `cpu` (an image model's text encoder)
//! takes nothing of the GPU.

use std::collections::{BTreeMap, BTreeSet};
use std::fmt;
use std::fs::File;
use std::io::{BufReader, Read};
use std::path::{Path, PathBuf};

use serde::de::{Error as _, IgnoredAny, MapAccess, SeqAccess, Visitor};
use serde::{Deserialize, Deserializer, Serialize};

use super::{io_error, Store, StoreError};
use crate::catalog::{extension, CatalogEntry, FileLoad, MAX_TEXT_FILE};

/// Where a model's weights are held, which decides what they take. Which one a device is needs the device opened:
/// `moqui_ml::store::need::held_on` and `held_on_device`.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "kebab-case")]
pub enum HeldOn {
    /// The CPU: floating point at f32, and with `quantize` linear weights at 8 bits.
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
    /// A CPU's class is `cpu`; a GPU's is not known, and taken to compute in bf16.
    fn from(held: HeldOn) -> LoadOn<'static> {
        LoadOn {
            held,
            class: match held {
                HeldOn::Cpu => Some("cpu"),
                HeldOn::Gpu => None,
            },
            bf16: true,
        }
    }
}

/// The device class of `kind` for the files' dtype rules and the entries' `keeps_up_on`: `cpu`, `cuda`, `metal`,
/// `vulkan` or `vulkan-integrated` (Vulkan on an `integrated` GPU, or any one not discrete); `None` for `auto` (not
/// opened yet).
pub fn device_class(kind: crate::device::DeviceKind, integrated: bool) -> Option<&'static str> {
    use crate::device::DeviceKind;
    Some(match kind {
        DeviceKind::Cpu => "cpu",
        DeviceKind::Cuda(_) => "cuda",
        DeviceKind::Metal(_) => "metal",
        DeviceKind::Vulkan(_) if integrated => "vulkan-integrated",
        DeviceKind::Vulkan(_) => "vulkan",
        DeviceKind::Auto => return None,
    })
}

impl HeldOn {
    /// The CPU or a GPU.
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

    /// Whether a load's `quantize` quantizes here: on candle's CPU only.
    pub fn quantizes(self) -> bool {
        self == HeldOn::Cpu
    }
}

/// The blocks a load quantizes its linear weights to, as `ec.ml.load` names them.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Blocks {
    /// `q8_0`: 34 bytes a block of 32.
    Q8,
    /// `q4_k`: 144 bytes a block of 256.
    Q4,
}

impl Blocks {
    fn of(setting: Option<&serde_json::Value>) -> Option<Blocks> {
        // a name `ec.ml.load` does not know fails there
        setting?
            .as_str()
            .map(|name| if name == "q4_k" { Blocks::Q4 } else { Blocks::Q8 })
    }

    /// The bytes of `numel` weights in rows of `cols`; `None` when a row is not whole blocks, which stays dense.
    fn bytes(self, numel: u64, cols: u64) -> Option<u64> {
        let (weights, bytes) = match self {
            Blocks::Q8 => (32, 34),
            Blocks::Q4 => (256, 144),
        };
        cols.is_multiple_of(weights)
            .then(|| (numel / weights).saturating_mul(bytes))
    }
}

/// How a model's script asks its linear weights to be quantized, by its settings: `quantize` on the CPU, `quantize_gpu` on a
/// GPU.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub struct Quantized {
    pub cpu: Option<Blocks>,
    pub gpu: Option<Blocks>,
}

impl Quantized {
    pub fn of(settings: &serde_json::Value) -> Quantized {
        Quantized {
            cpu: Blocks::of(settings.get("quantize")),
            gpu: Blocks::of(settings.get("quantize_gpu")),
        }
    }

    /// What a load held `on` makes.
    fn on(self, on: HeldOn) -> Option<Blocks> {
        if on.is_cpu() {
            self.cpu.filter(|_| on.quantizes())
        } else {
            self.gpu
        }
    }
}

/// `true` is `quantize` at 8 bits.
impl From<bool> for Quantized {
    fn from(quantize: bool) -> Quantized {
        Quantized {
            cpu: quantize.then_some(Blocks::Q8),
            gpu: None,
        }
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

/// [`weight_bytes`] held `on`, loaded as `load` says, quantized as the model asks there (a file not loaded dense): a float
/// matrix whose rows are whole blocks at their size, a table at the file's dtype (the module doc).
pub fn weight_bytes_with(
    path: &Path,
    dtype: Option<&str>,
    on: HeldOn,
    quantize: impl Into<Quantized>,
    load: &FileLoad,
) -> Result<u64, StoreError> {
    weight_bytes_on(path, dtype, on.into(), quantize, load)
}

/// [`weight_bytes_with`] on the device `on` describes: the file at the dtype its rules give there (`dtype` the model's).
pub fn weight_bytes_on(
    path: &Path,
    dtype: Option<&str>,
    on: LoadOn<'_>,
    quantize: impl Into<Quantized>,
    load: &FileLoad,
) -> Result<u64, StoreError> {
    let cpu = on.held.is_cpu();
    let quantize = quantize.into().on(on.held).filter(|_| load.quantize);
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
            let file = File::open(path).map_err(io_error(path))?;
            let size = file.metadata().map_err(io_error(path))?.len();
            if size > MAX_TEXT_FILE {
                return Err(bad(path, format!("an index over {} MiB", MAX_TEXT_FILE >> 20)));
            }
            let index: ShardIndex =
                serde_json::from_reader(BufReader::new(file.take(size))).map_err(|e| bad(path, e))?;
            let dir = path.parent().unwrap_or(Path::new("."));
            let mut total = 0;
            for shard in &index.weight_map.0 {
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
pub fn is_table(name: &str) -> bool {
    let Some(module) = name.strip_suffix(".weight") else {
        return false;
    };
    let module = match module.rsplit_once('.') {
        Some((parent, n)) if !n.is_empty() && n.bytes().all(|b| b.is_ascii_digit()) => parent,
        _ => module,
    };
    module.ends_with("embed_tokens") || module.ends_with("_embedding")
}

/// What a file's floating point tensors are held at: `dtype` asked (as the catalog names it), else f32 on a CPU, else
/// the file's own, or f32 for bf16 on a GPU without it.
#[derive(Clone, Copy)]
struct Target<'a> {
    dtype: Option<&'a str>,
    cpu: bool,
    bf16: bool,
}

/// The shard files a `*.safetensors.index.json` names, each once.
#[derive(Deserialize)]
struct ShardIndex {
    weight_map: Shards,
}

struct Shards(BTreeSet<String>);

impl<'de> Deserialize<'de> for Shards {
    fn deserialize<D: Deserializer<'de>>(deserializer: D) -> Result<Self, D::Error> {
        struct Names;
        impl<'de> Visitor<'de> for Names {
            type Value = Shards;

            fn expecting(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
                f.write_str("a map of tensors to their files")
            }

            fn visit_map<A: MapAccess<'de>>(self, mut map: A) -> Result<Shards, A::Error> {
                let mut shards = BTreeSet::new();
                while let Some((IgnoredAny, shard)) = map.next_entry::<IgnoredAny, String>()? {
                    shards.insert(shard);
                }
                Ok(Shards(shards))
            }
        }
        deserializer.deserialize_map(Names)
    }
}

/// A tensor of a safetensors header.
#[derive(Deserialize)]
struct Tensor {
    #[serde(default)]
    dtype: String,
    shape: Shape,
}

/// A tensor's shape, folded as it is read: its elements (`None` past 64 bits), its dimensions and the last of them.
#[derive(Default)]
struct Shape {
    numel: Option<u64>,
    dims: usize,
    last: u64,
}

impl<'de> Deserialize<'de> for Shape {
    fn deserialize<D: Deserializer<'de>>(deserializer: D) -> Result<Self, D::Error> {
        struct Dims;
        impl<'de> Visitor<'de> for Dims {
            type Value = Shape;

            fn expecting(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
                f.write_str("a tensor's shape")
            }

            fn visit_seq<A: SeqAccess<'de>>(self, mut dims: A) -> Result<Shape, A::Error> {
                let mut shape = Shape {
                    numel: Some(1),
                    ..Shape::default()
                };
                while let Some(dim) = dims.next_element::<u64>()? {
                    shape.numel = shape.numel.and_then(|n| n.checked_mul(dim));
                    shape.dims += 1;
                    shape.last = dim;
                }
                Ok(shape)
            }
        }
        deserializer.deserialize_seq(Dims)
    }
}

/// How a safetensors file's tensors are held, which adds them up as the header is read: a header may name very many, so
/// none is kept but the token tables and output heads, which are few.
struct Tally<'a> {
    target: Target<'a>,
    quantize: Option<Blocks>,
    only: Option<&'a str>,
}

impl<'de> Visitor<'de> for Tally<'_> {
    type Value = u64;

    fn expecting(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str("a safetensors header")
    }

    fn visit_map<A: MapAccess<'de>>(self, mut header: A) -> Result<u64, A::Error> {
        let asked = match self.target.dtype {
            Some("f16" | "bf16") => Some(2),
            Some(_) => Some(4),
            None if self.target.cpu => Some(4),
            None => None,
        };
        let mut total = 0u64;
        // the output head a script makes of a token table with no `lm_head` beside it (transformer.js ties them): its
        // bytes, by the name of the `lm_head.weight` that would stand in its place
        let mut tied: BTreeMap<String, u64> = BTreeMap::new();
        let mut heads: BTreeSet<String> = BTreeSet::new();
        while let Some(name) = header.next_key::<String>()? {
            if name.ends_with("lm_head.weight") {
                heads.insert(name.clone());
            }
            if name == "__metadata__" || self.only.is_some_and(|only| !name.starts_with(only)) {
                header.next_value::<IgnoredAny>()?;
                continue;
            }
            let Tensor { dtype, shape } = header.next_value()?;
            let numel = shape
                .numel
                .ok_or_else(|| A::Error::custom(format!("{name} has a shape too large to be real")))?;
            let (own, float) = match dtype.as_str() {
                "F64" | "I64" | "U64" => (8, dtype == "F64"),
                "F32" | "I32" | "U32" => (4, dtype == "F32"),
                "F16" | "BF16" | "I16" | "U16" => (2, dtype.starts_with('F') || dtype == "BF16"),
                _ => (1, dtype.starts_with("F8")),
            };
            let blocks = self.quantize.filter(|_| float && shape.dims == 2);
            if let Some(quantized) = blocks.and_then(|blocks| blocks.bytes(numel, shape.last)) {
                if !is_table(&name) {
                    total = total.saturating_add(quantized);
                    continue;
                }
                let own = if dtype == "BF16" && !self.target.cpu && !self.target.bf16 {
                    // at f32, unless its script asks for something else
                    asked.unwrap_or(4)
                } else {
                    own
                };
                total = total.saturating_add(numel.saturating_mul(own));
                if let Some(root) = name.strip_suffix("embed_tokens.weight") {
                    let root = root.strip_suffix("model.").unwrap_or(root);
                    let head = tied.entry(format!("{root}lm_head.weight")).or_default();
                    *head = head.saturating_add(quantized);
                }
                continue;
            }
            let size = match asked {
                Some(asked) if float => asked,
                // a GPU that does not compute in bf16 loads a bf16 tensor at f32 (weights::target_dtype)
                None if dtype == "BF16" && !self.target.bf16 => 4,
                _ => own,
            };
            total = total.saturating_add(numel.saturating_mul(size));
        }
        let made = tied.iter().filter(|(head, _)| !heads.contains(*head));
        Ok(made.fold(total, |total, (_, bytes)| total.saturating_add(*bytes)))
    }
}

fn safetensors_bytes(
    path: &Path,
    target: Target<'_>,
    quantize: Option<Blocks>,
    only: Option<&str>,
) -> Result<u64, StoreError> {
    let mut file = File::open(path).map_err(io_error(path))?;
    let mut len = [0u8; 8];
    file.read_exact(&mut len).map_err(io_error(path))?;
    let len = u64::from_le_bytes(len);
    if len > MAX_HEADER {
        return Err(bad(path, format!("a header of {len} bytes")));
    }
    let tally = Tally { target, quantize, only };
    let mut header = serde_json::Deserializer::from_reader(BufReader::new(file.take(len)));
    let total = header.deserialize_map(tally).map_err(|e| bad(path, e))?;
    header.end().map_err(|e| bad(path, e))?;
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
        let quantize = Quantized::of(&entry.settings);
        for file in entry.weight_files() {
            if !on.held.is_cpu() && file.load.on_cpu(&entry.settings) {
                continue;
            }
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
    quantize: impl Into<Quantized>,
    working_bytes: u64,
) -> Result<Need, StoreError> {
    need_of_files_on(files, dtype, on.into(), quantize, working_bytes)
}

/// [`need_of_files_with`] on the device `on` describes, each file at the dtype its rules give there.
pub fn need_of_files_on(
    files: &[(PathBuf, FileLoad)],
    dtype: Option<&str>,
    on: LoadOn<'_>,
    quantize: impl Into<Quantized>,
    working_bytes: u64,
) -> Result<Need, StoreError> {
    let quantize = quantize.into();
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
