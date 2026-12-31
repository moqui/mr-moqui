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

//! Weights (plans/archive/Machine-Learning.md §2.1.2, Weights; §2.1.4): safetensors files, single or sharded through
//! `model.safetensors.index.json`, and GGUF files, loaded into a [`StateDict`] read by the checkpoint's own names.
//!
//! - Floating point tensors load at the dtype asked for; with none asked, f32 on the CPU (a bf16 checkpoint is
//!   converted, as candle computes in f32 there) and each tensor's own dtype on a GPU. Integer tensors stay as they are.
//! - A GGUF's quantized tensors stay quantized, for [`StateDict::matmul`] (candle's `QMatMul`); its f32, f16 and bf16
//!   tensors load as the others do. A llama, Qwen2 or Qwen3 GGUF's tensors are named as transformers names them, its
//!   own names answering too, and [`StateDict::config`] gives the `config.json` its metadata stands for (hf.rs).
//! - With [`LoadOptions::quantize`] on candle's CPU, a safetensors load reads no tensor up front: each is read from its
//!   file (kept open from the load) at its first use and kept. A linear weight [`StateDict::matmul`] takes is quantized
//!   (q8_0) straight from the file's bytes, a few rows at a time in f32, and only the quantized copy is kept; `get`
//!   reads the dense tensor and keeps it, or for a weight already quantized gives a copy it does not keep; what neither
//!   takes is never read. Such a load is its own in the cache, not shared with a dense one
//!   (plans/archive/Machine-Learning.md D35, D40).
//! - [`LoadOptions::only`] loads the tensors under one name prefix (a speech codec's decoder without its encoder).
//! - Each load goes through a process-wide cache keyed by the files' canonical paths, their identity (size, modified
//!   time and a hash of the header), the dtype, the device, the quantization and the prefix, so every session shares
//!   one copy for as long as one holds it (a session's runtime holds its loads); the whole file's hash is a check when
//!   asked (cache.rs).
//! - Every file, an index's shards included, resolves inside [`LoadOptions::root`] when one is given, and a shard is
//!   named by a plain relative path.
//! - A pickle (`.pth`, `.pt`, `.bin`, `.ckpt`, `.pkl`) is refused by its extension: unpickling runs code.

mod cache;
pub(crate) mod gguf;
pub mod hf;
pub(crate) mod repack;
mod safetensors;

use std::collections::BTreeMap;
use std::path::{Path, PathBuf};
use std::sync::{Arc, OnceLock};

use candle_core::quantized::{QMatMul, QTensor};

use crate::error::{Error, OpContext, Result};
use crate::ops::linear::LinearWeight;
use crate::tensor::{DType, Device, Tensor};

pub(crate) use cache::file_sha256;
pub use cache::{cached_count, Verify};
#[cfg(test)]
pub(crate) use cache::{is_cached, reads};
pub(crate) use gguf::value_to_json as gguf_value_to_json;

/// One tensor of a checkpoint.
#[derive(Debug, Clone)]
pub enum Weight {
    Dense(Tensor),
    /// A GGUF k-quant or other block-quantized tensor, kept as it is for matrix multiplies (a candle escape: candle's
    /// `QTensor`; another engine would dequantize at load, plans/archive/ML-Burn-Engine.md §2, Weights).
    Quantized(Arc<QTensor>),
}

impl Weight {
    /// The tensor's dims, as PyTorch's shape (out, in for a linear layer's weight).
    pub fn dims(&self) -> &[usize] {
        match self {
            Weight::Dense(t) => t.dims(),
            Weight::Quantized(q) => q.shape().dims(),
        }
    }

    /// The bytes this tensor holds in memory.
    pub fn size_in_bytes(&self) -> usize {
        match self {
            Weight::Dense(t) => t.elem_count() * t.dtype().size_in_bytes(),
            Weight::Quantized(q) => q.storage_size_in_bytes(),
        }
    }
}

/// How to load: the dtype of floating point tensors (`None`: f32 on the CPU, the file's own on a GPU), the device, and
/// how a file's identity is checked for the cache.
#[derive(Debug, Clone)]
pub struct LoadOptions {
    pub dtype: Option<DType>,
    pub device: Device,
    pub verify: Verify,
    /// The directory every file must resolve inside (symlinks followed): the files given, an index's shards. `None`
    /// allows any; the model store sets the model's own directory.
    pub root: Option<PathBuf>,
    /// Linear weights multiplied quantized, and held only so, on candle's CPU.
    pub quantize: Option<Quantize>,
    /// The same on a GPU: quantized on the CPU, a weight at a time, and held on the GPU.
    pub quantize_gpu: Option<Quantize>,
    /// Only the tensors whose names start with this (named in full, as in the file).
    pub only: Option<String>,
    /// A GGUF's CPU tensors mapped from the file rather than copied (on Unix; gguf.rs): its engine's `ml@map-weights`.
    pub map_weights: bool,
}

/// A block quantization for linear weights, quantized in memory from the publisher's files (nothing is written).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum Quantize {
    /// 8-bit, blocks of 32 with an f16 scale (GGUF's `Q8_0`).
    Q8_0,
    /// 4-bit, blocks of 256 (GGUF's `Q4_K`), made without an importance matrix.
    Q4K,
}

impl Quantize {
    /// The name scripts give it.
    pub fn as_str(self) -> &'static str {
        match self {
            Quantize::Q8_0 => "q8_0",
            Quantize::Q4K => "q4_k",
        }
    }

    /// The quantization named `name`.
    pub fn parse(name: &str) -> Option<Quantize> {
        match name {
            "q8_0" => Some(Quantize::Q8_0),
            "q4_k" => Some(Quantize::Q4K),
            _ => None,
        }
    }

    fn ggml(self) -> candle_core::quantized::GgmlDType {
        match self {
            Quantize::Q8_0 => candle_core::quantized::GgmlDType::Q8_0,
            Quantize::Q4K => candle_core::quantized::GgmlDType::Q4K,
        }
    }
}

impl Default for LoadOptions {
    fn default() -> Self {
        LoadOptions {
            dtype: None,
            device: Device::Cpu,
            verify: Verify::Header,
            root: None,
            quantize: None,
            quantize_gpu: None,
            only: None,
            map_weights: true,
        }
    }
}

/// The dtype [`StateDict::held`] reads a tensor at.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Hold {
    /// The load's, as `get` gives it.
    Load,
    /// The file's own, when the load reads tensors at their first use (a quantizing load): a bf16 embedding table held
    /// at half of f32's bytes. A load that read everything up front gives what it holds.
    File,
}

/// The file format of a loaded checkpoint.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Format {
    Safetensors,
    Gguf,
}

/// A checkpoint's metadata: safetensors' `__metadata__` strings, or a GGUF's key/value pairs.
#[derive(Debug)]
enum Meta {
    Safetensors(BTreeMap<String, String>),
    Gguf(BTreeMap<String, candle_core::quantized::gguf_file::Value>),
}

/// One tensor of a load as it is held.
#[derive(Debug)]
enum Held {
    /// Read at load.
    Ready(Weight),
    /// A quantizing load's tensor, read from its file at its first use (safetensors.rs).
    Lazy(safetensors::Lazy),
}

/// The tensors of one load, shared by every [`StateDict`] made from it.
#[derive(Debug)]
pub(crate) struct Loaded {
    tensors: BTreeMap<String, Held>,
    meta: Meta,
    format: Format,
    dtype: DType,
    /// The dtype asked for, which decides each lazy tensor's (as [`target_dtype`]).
    asked: Option<DType>,
    device: Device,
    files: Vec<PathBuf>,
    /// The quantization this load makes (asked for of a safetensors checkpoint on this device).
    quantize: Option<Quantize>,
    only: Option<String>,
    /// Each key file's SHA-256 (the files given, then an index's shards), once a load asked to verify them.
    sha256: OnceLock<Vec<String>>,
    /// A GGUF's own names of the tensors held by transformers' names (hf.rs), each answering as the tensor it names.
    aliases: BTreeMap<String, String>,
}

/// A checkpoint's tensors by name, as PyTorch's `state_dict`, seen through an optional prefix. Cheap to clone: the
/// tensors are shared with every other session that loaded the same files.
#[derive(Debug, Clone)]
pub struct StateDict {
    loaded: Arc<Loaded>,
    prefix: String,
}

/// Loads `files`: one or more `.safetensors` files, a `model.safetensors.index.json` (its shards are read from beside
/// it), or one `.gguf` file. A load of the same files at the same dtype, device, quantization and prefix that another
/// session still holds is shared, not read again.
pub fn load(files: &[PathBuf], options: &LoadOptions) -> Result<StateDict> {
    if files.is_empty() {
        return Err(Error::invalid("load", "no weight files given"));
    }
    for file in files {
        refuse_pickle(file)?;
    }
    let root = match &options.root {
        Some(root) => Some(root.canonicalize().map_err(|e| Error::io(root, e))?),
        None => None,
    };
    let options = LoadOptions {
        root,
        quantize: quantizes(files, options),
        ..options.clone()
    };
    let loaded = cache::load_shared(files, &options)?;
    Ok(StateDict {
        loaded,
        prefix: String::new(),
    })
}

/// The quantization a load of `files` makes: the one asked for on its device, of a safetensors checkpoint (a GGUF's
/// weights are as its publisher quantized them).
fn quantizes(files: &[PathBuf], options: &LoadOptions) -> Option<Quantize> {
    let gguf = files.iter().any(|f| has_ext(f, "gguf"));
    let asked = if options.device.is_cpu() {
        options.quantize
    } else {
        options.quantize_gpu
    };
    asked.filter(|_| !gguf)
}

/// Refuses a pickle by its extension: loading one runs whatever code it holds.
pub fn refuse_pickle(path: &Path) -> Result<()> {
    let ext = path
        .extension()
        .and_then(|e| e.to_str())
        .unwrap_or("")
        .to_ascii_lowercase();
    if matches!(ext.as_str(), "pth" | "pt" | "bin" | "ckpt" | "pkl" | "pickle") {
        return Err(Error::Refused {
            path: path.to_path_buf(),
            reason: "a PyTorch pickle runs code when loaded; use the safetensors or GGUF file".to_string(),
        });
    }
    Ok(())
}

/// Refuses `path` (canonical) when it is not inside `root` (canonical).
pub(crate) fn check_root(path: &Path, root: Option<&Path>) -> Result<()> {
    match root {
        Some(root) if !path.starts_with(root) => Err(Error::Refused {
            path: path.to_path_buf(),
            reason: format!("outside the model's directory {}", root.display()),
        }),
        _ => Ok(()),
    }
}

/// Reads the files of one load (cache.rs calls this on a miss). `files` are canonical.
fn read_files(files: &[PathBuf], options: &LoadOptions) -> Result<Loaded> {
    let gguf = files.iter().filter(|f| has_ext(f, "gguf")).count();
    if gguf > 0 {
        let [file] = files else {
            return Err(Error::invalid("load", "a GGUF checkpoint is one file, loaded alone"));
        };
        let gguf::GgufRead {
            mut tensors,
            meta,
            dtype,
            mut aliases,
        } = gguf::read(file, options)?;
        if let Some(only) = &options.only {
            // by the names held (transformers' for a renamed GGUF), an alias kept with the tensor it names
            tensors.retain(|name, _| name.starts_with(only.as_str()));
            aliases.retain(|_, held| tensors.contains_key(held));
        }
        return Ok(Loaded {
            tensors: tensors.into_iter().map(|(k, w)| (k, Held::Ready(w))).collect(),
            meta: Meta::Gguf(meta),
            format: Format::Gguf,
            dtype,
            asked: options.dtype,
            device: options.device.clone(),
            files: files.to_vec(),
            quantize: None,
            only: options.only.clone(),
            sha256: OnceLock::new(),
            aliases,
        });
    }
    let shards = safetensors::shard_files(files, options.root.as_deref())?;
    let mut tensors = BTreeMap::new();
    let mut meta = BTreeMap::new();
    let mut dtype = options.dtype.unwrap_or(DType::F32);
    for shard in &shards {
        let read = safetensors::read(shard, options)?;
        for (name, held) in read.tensors {
            if tensors.insert(name.clone(), held).is_some() {
                return Err(Error::format(
                    shard,
                    format!("tensor '{name}' is in more than one shard"),
                ));
            }
        }
        meta.extend(read.metadata);
        dtype = read.dtype;
    }
    Ok(Loaded {
        tensors,
        meta: Meta::Safetensors(meta),
        format: Format::Safetensors,
        dtype,
        asked: options.dtype,
        device: options.device.clone(),
        files: shards,
        quantize: options.quantize,
        only: options.only.clone(),
        sha256: OnceLock::new(),
        aliases: BTreeMap::new(),
    })
}

pub(crate) fn has_ext(path: &Path, ext: &str) -> bool {
    path.extension()
        .and_then(|e| e.to_str())
        .is_some_and(|e| e.eq_ignore_ascii_case(ext))
}

/// The dtype floating point tensors load at: the one asked for, else f32 on the CPU and the file's own elsewhere, or
/// f32 on a GPU that does not compute in the file's (bf16 on NVIDIA's Vulkan).
pub(crate) fn target_dtype(asked: Option<DType>, file_dtype: DType, device: &Device) -> DType {
    match asked {
        Some(d) => d,
        None if device.is_cpu() || !device.supports_dtype(file_dtype) => DType::F32,
        None => file_dtype,
    }
}

impl StateDict {
    fn full(&self, name: &str) -> String {
        format!("{}{name}", self.prefix)
    }

    fn held_ref(&self, name: &str) -> Result<&Held> {
        let full = self.full(name);
        let found = self.loaded.tensors.get(&full).or_else(|| {
            let held = self.loaded.aliases.get(&full)?;
            self.loaded.tensors.get(held)
        });
        found.ok_or(Error::NotFound {
            what: "tensor",
            name: full,
        })
    }

    /// The dtype a lazy tensor of the file's `file_dtype` is read at for `get`.
    fn load_dtype(&self, file_dtype: DType) -> DType {
        if file_dtype.is_float() {
            target_dtype(self.loaded.asked, file_dtype, &self.loaded.device)
        } else {
            file_dtype
        }
    }

    /// A tensor by name, dense. A quantized tensor is dequantized to the load's dtype, a copy made on each call: use
    /// [`StateDict::matmul`] for a quantized linear weight. A quantizing load reads the tensor from its file at the
    /// first call and keeps it, unless a layer took it quantized: then each call reads a copy it does not keep.
    pub fn get(&self, name: &str) -> Result<Tensor> {
        self.get_kept(name).map(|(t, _)| t)
    }

    /// [`StateDict::get`], and whether the tensor given is the load's own (shared, held by the load) rather than a copy
    /// made for the call (a quantized tensor dequantized, or a quantizing load's weight read again).
    pub fn get_kept(&self, name: &str) -> Result<(Tensor, bool)> {
        match self.held_ref(name)? {
            Held::Ready(Weight::Dense(t)) => Ok((t.clone(), true)),
            Held::Ready(Weight::Quantized(q)) => Ok((self.dequantize(name, q)?, false)),
            Held::Lazy(lazy) => lazy.get(self.load_dtype(lazy.dtype()), &self.loaded.device),
        }
    }

    /// A tensor by name, dense, held at `hold`'s dtype ([`Hold::File`]: the file's own when this load reads tensors at
    /// their first use). Kept by the load as `get`'s is.
    pub fn held(&self, name: &str, hold: Hold) -> Result<Tensor> {
        match (self.held_ref(name)?, hold) {
            (Held::Lazy(lazy), Hold::File) => {
                let device = &self.loaded.device;
                let own = lazy.dtype();
                // a GPU without the file's dtype (bf16 on NVIDIA's Vulkan) holds it as any other tensor
                let to = if device.is_cpu() || device.supports_dtype(own) {
                    own
                } else {
                    self.load_dtype(own)
                };
                lazy.dense(to, device)
            }
            _ => self.get(name),
        }
    }

    /// The dtype `get` gives the tensor at, without reading it.
    pub fn get_dtype(&self, name: &str) -> Result<DType> {
        Ok(match self.held_ref(name)? {
            Held::Ready(Weight::Dense(t)) => t.dtype(),
            Held::Ready(Weight::Quantized(_)) => self.loaded.dtype,
            Held::Lazy(lazy) => self.load_dtype(lazy.dtype()),
        })
    }

    fn dequantize(&self, name: &str, q: &QTensor) -> Result<Tensor> {
        // a quantized weight is candle's, on a candle device
        let device = self.loaded.device.as_candle().unwrap_or(&candle_core::Device::Cpu);
        let t = q
            .dequantize(device)
            .map_err(crate::tensor::Error::from)
            .and_then(Tensor::from_candle)
            .map_err(|e| Error::op(&format!("dequantize {}", self.full(name)), &[], e))?;
        t.to_dtype(self.loaded.dtype)
            .op(&format!("to_dtype {}", self.full(name)), &[("weight", &t)])
    }

    /// A tensor by name as it is held, dense or quantized: a quantizing load's linear weight that `matmul` took is
    /// quantized (as `is_quantized` says), its other tensors are read dense (and kept).
    pub fn weight(&self, name: &str) -> Result<Weight> {
        match self.held_ref(name)? {
            Held::Ready(w) => Ok(w.clone()),
            Held::Lazy(lazy) => match lazy.quantized_now() {
                Some(q) => Ok(Weight::Quantized(q)),
                None => self.get(name).map(Weight::Dense),
            },
        }
    }

    /// Whether the tensor is held quantized: a GGUF's quantized one, or a quantizing load's linear weight once
    /// `matmul` took it.
    pub fn is_quantized(&self, name: &str) -> Result<bool> {
        Ok(match self.held_ref(name)? {
            Held::Ready(w) => matches!(w, Weight::Quantized(_)),
            Held::Lazy(lazy) => lazy.is_quantized(),
        })
    }

    /// The tensor's dims, without reading it.
    pub fn shape(&self, name: &str) -> Result<Vec<usize>> {
        Ok(match self.held_ref(name)? {
            Held::Ready(w) => w.dims().to_vec(),
            Held::Lazy(lazy) => lazy.shape().to_vec(),
        })
    }

    /// The dense tensors the load holds for `name` now, reading nothing.
    pub fn held_now(&self, name: &str) -> Vec<Tensor> {
        match self.held_ref(name) {
            Ok(Held::Ready(Weight::Dense(t))) => vec![t.clone()],
            Ok(Held::Lazy(lazy)) => lazy.dense_now(),
            _ => Vec::new(),
        }
    }

    /// A linear layer's weight `(out, in)` for `x @ w.T`: quantized weights stay quantized, dense ones are used as they
    /// are, and a quantizing load quantizes the weight at its first use (a matrix whose rows are whole blocks) and
    /// holds only that. Its `forward` takes `(.., in)` and gives `(.., out)`.
    pub fn matmul(&self, name: &str) -> Result<LinearWeight> {
        let q = match self.held_ref(name)? {
            Held::Ready(Weight::Dense(t)) => return Ok(LinearWeight::Dense(t.clone())),
            Held::Ready(Weight::Quantized(q)) => Arc::clone(q),
            Held::Lazy(lazy) => {
                let quantized = self.loaded.quantize.map(|q| lazy.quantized(q, &self.loaded.device));
                match quantized.transpose()?.flatten() {
                    Some(q) => q,
                    None => return self.get(name).map(LinearWeight::Dense),
                }
            }
        };
        QMatMul::from_arc(q)
            .map_err(crate::tensor::Error::from)
            .and_then(LinearWeight::from_qmatmul)
            .map_err(|e| Error::op(&format!("matmul weight {}", self.full(name)), &[], e))
    }

    pub fn has(&self, name: &str) -> bool {
        let full = self.full(name);
        self.loaded.tensors.contains_key(&full) || self.loaded.aliases.contains_key(&full)
    }

    /// The `config.json` (transformers' names) a GGUF of a known architecture stands for, from its metadata (hf.rs);
    /// `None` for a safetensors load or another architecture.
    pub fn config(&self) -> Option<serde_json::Value> {
        match &self.loaded.meta {
            Meta::Gguf(m) => hf::config(m, !self.loaded.tensors.contains_key("lm_head.weight")),
            Meta::Safetensors(_) => None,
        }
    }

    /// The names under this view's prefix, the prefix taken off, sorted (a GGUF's renamed tensors by transformers'
    /// names only).
    pub fn keys(&self) -> Vec<String> {
        let under = self
            .loaded
            .tensors
            .range(self.prefix.clone()..)
            .map(|(k, _)| k.strip_prefix(&self.prefix));
        under.map_while(|k| k.map(str::to_string)).collect()
    }

    /// The tensors under `prefix` (`model.layers.0` or `model.layers.0.`), named without it, as a module made from a
    /// weight prefix reads them.
    pub fn prefix(&self, prefix: &str) -> StateDict {
        let mut full = self.full(prefix);
        if !full.is_empty() && !full.ends_with('.') {
            full.push('.');
        }
        StateDict {
            loaded: Arc::clone(&self.loaded),
            prefix: full,
        }
    }

    /// The checkpoint's metadata as JSON: safetensors' `__metadata__` strings, or every GGUF key with its value.
    pub fn meta(&self) -> serde_json::Value {
        match &self.loaded.meta {
            Meta::Safetensors(m) => {
                let map = m
                    .iter()
                    .map(|(k, v)| (k.clone(), serde_json::Value::String(v.clone())))
                    .collect();
                serde_json::Value::Object(map)
            }
            Meta::Gguf(m) => {
                let map = m.iter().map(|(k, v)| (k.clone(), gguf::value_to_json(v))).collect();
                serde_json::Value::Object(map)
            }
        }
    }

    /// One metadata value by key, without converting the rest (a GGUF's vocabulary is large).
    pub fn meta_value(&self, key: &str) -> Option<serde_json::Value> {
        match &self.loaded.meta {
            Meta::Safetensors(m) => m.get(key).map(|v| serde_json::Value::String(v.clone())),
            Meta::Gguf(m) => m.get(key).map(gguf::value_to_json),
        }
    }

    /// The raw GGUF metadata, for the tokenizer built from a GGUF's vocabulary.
    pub fn gguf_meta(&self) -> Option<&BTreeMap<String, candle_core::quantized::gguf_file::Value>> {
        match &self.loaded.meta {
            Meta::Gguf(m) => Some(m),
            Meta::Safetensors(_) => None,
        }
    }

    pub fn format(&self) -> Format {
        self.loaded.format
    }

    /// The quantization this load makes of its linear weights (none on a GPU and for a GGUF).
    pub fn quantize(&self) -> Option<Quantize> {
        self.loaded.quantize
    }

    /// Each file's SHA-256 (the files given, then an index's shards), when a load asked to verify them.
    pub fn sha256(&self) -> Option<&[String]> {
        self.loaded.sha256.get().map(Vec::as_slice)
    }

    /// The dtype a quantized tensor dequantizes to, and floating point tensors loaded at on the CPU (on a GPU with no
    /// dtype asked, each keeps its file's own).
    pub fn dtype(&self) -> DType {
        self.loaded.dtype
    }

    pub fn device(&self) -> &Device {
        &self.loaded.device
    }

    /// The files read, canonical (a sharded checkpoint's shards, not its index).
    pub fn files(&self) -> &[PathBuf] {
        &self.loaded.files
    }

    /// The bytes the load's tensors hold now, whatever this view's prefix (a quantizing load's, those read so far).
    pub fn size_in_bytes(&self) -> usize {
        let held = |h: &Held| match h {
            Held::Ready(w) => w.size_in_bytes(),
            Held::Lazy(lazy) => lazy.size_in_bytes(),
        };
        self.loaded.tensors.values().map(held).sum()
    }

    /// Whether two views share one load (the cache's test).
    pub fn same_load(&self, other: &StateDict) -> bool {
        Arc::ptr_eq(&self.loaded, &other.loaded)
    }

    /// How many state dicts and holders share this load (for the tests).
    #[cfg(test)]
    pub(crate) fn holders(&self) -> usize {
        Arc::strong_count(&self.loaded)
    }

    /// Whether two loads are of the same files at the same dtype, device, quantization and prefix (one may be a read of
    /// them since changed).
    pub fn same_files(&self, other: &StateDict) -> bool {
        let (a, b) = (&self.loaded, &other.loaded);
        a.files == b.files
            && a.dtype == b.dtype
            && a.quantize == b.quantize
            && a.only == b.only
            && crate::device::device_key(&a.device) == crate::device::device_key(&b.device)
    }
}

#[cfg(test)]
#[path = "tests.rs"]
mod tests;
