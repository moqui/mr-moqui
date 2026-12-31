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

//! Qwen4's whole text model from a GGUF's two shards (the body and the engram), or Qwen3.5's MoE from its one, on the CPU or placed across a GPU
//! and the CPU ([`Placement`]): the loader and the forward pass, as llama.cpp's `llama_model_qwen4exp::graph` runs it.
//!
//! The residual starts as `hc` copies of the token's embedding; each of the 40 layers mixes it into the token mixer
//! (Gated DeltaNet, or full attention every fourth layer) and writes the output back, then the same for the experts; the
//! second layer first adds the per-layer n-gram embedding. A last mix with no injection is the output norm, and the
//! output head gives the logits. The MTP block (the GGUF's last `blk`) is loaded where the placement asks for it
//! ([`super::mtp`]).
//!
//! An image's tokens take the rows of its [`EncodedImage`](super::vision::EncodedImage) for embeddings, and turn by
//! its rows and columns ([`super::positions`]); a call may hold a part of one, so a prompt's pieces are the same size
//! with images or without.

use std::fs::File;
use std::path::{Path, PathBuf};
use std::sync::Arc;

use candle_core::quantized::gguf_file::{Content, Value};
use candle_core::quantized::{QMatMul, QTensor};

use super::arch::Arch;
use super::attention::{Attention, AttentionState};
use super::delta_net::{DeltaState, GatedDeltaNet, Projections};
use super::engram::EngramTable;
use super::hyper::{Before, HyperConnection};
use super::moe::{Expert, Experts, Moe};
use super::mtp::Mtp;
use super::ngram::{NgramHash, NgramHistory};
use super::placement::{ModelSizes, PlacementConfig, Plan};
use super::ple::{Ple, PleState, Projected};
use super::positions::{write_embeds, Images, Rope, Turns};
use super::qsa::Indexer;
use super::vision::ImageSpan;
use crate::error::{Error, OpContext, Result};
use crate::ops::linear::{Linear, LinearWeight};
use crate::tensor::{DType, Device, Tensor};

const OP: &str = "qwen4.model";

/// A GGUF body being read: its header, and its file, read for a discrete GPU's tensors and the dense ones (dequantized
/// into memory of their own) and mapped at the first quantized tensor that borrows its blocks from the map: one kept on
/// the CPU (the experts a [`Placement`] leaves there), or any on Metal (crate::weights::gguf::borrows). The file mapped
/// is the one whose header was read, so a file renamed over it meanwhile is not mixed in. A model wholly on discrete GPUs
/// is never mapped, and the map holds none of their pages.
struct Gguf {
    path: PathBuf,
    file: File,
    /// Whether the CPU's and Metal's tensors are mapped (`ml@map-weights`, on Unix).
    map_weights: bool,
    /// The map, once a tensor asked for it: `Some(None)` when mapping is off or the file does not map (it is read).
    map: Option<Option<Arc<memmap2::Mmap>>>,
    /// The bytes of the tensors lent blocks from the map: what the model holds as file pages.
    mapped_bytes: u64,
    content: Content,
    arch: Arch,
    /// Where the dense weights go.
    device: Device,
}

impl Gguf {
    fn open(path: &Path, device: &Device, map_weights: bool) -> Result<Self> {
        let mut file = File::open(path).map_err(|source| Error::Io {
            path: path.to_path_buf(),
            source,
        })?;
        let content = Content::read(&mut file).map_err(|e| Error::format(path, e))?;
        let arch = Arch::of(&content).map_err(|e| Error::format(path, e))?;
        Ok(Gguf {
            path: path.to_path_buf(),
            file,
            map_weights,
            map: None,
            mapped_bytes: 0,
            content,
            arch,
            device: device.clone(),
        })
    }

    /// Whether the file has the tensor `name`.
    fn has(&self, name: &str) -> bool {
        self.content.tensor_infos.contains_key(name)
    }

    fn fail(&self, e: impl std::fmt::Display) -> Error {
        Error::format(&self.path, e)
    }

    fn meta(&self, key: &str) -> Result<&Value> {
        let key = self.arch.key(key);
        match self.content.metadata.get(&key) {
            Some(v) => Ok(v),
            None => Err(Error::NotFound {
                what: "metadata",
                name: key,
            }),
        }
    }

    fn usize(&self, key: &str) -> Result<usize> {
        let v = self.meta(key)?;
        int(v)
            .map(|n| n as usize)
            .ok_or_else(|| self.fail(format!("{key}: {v:?} is not a whole number")))
    }

    fn f64(&self, key: &str) -> Result<f64> {
        Ok(self.meta(key)?.to_f32().map_err(|e| self.fail(e))? as f64)
    }

    fn u64s(&self, key: &str) -> Result<Vec<u64>> {
        let values = self.meta(key)?.to_vec().map_err(|e| self.fail(e))?;
        values
            .iter()
            .map(|v| int(v).ok_or_else(|| self.fail(format!("{key}: {v:?} is not a whole number"))))
            .collect()
    }

    /// A tensor as stored, on `device`: borrowed from the map on the CPU and Metal.
    fn qtensor_on(&mut self, name: &str, device: &Device) -> Result<QTensor> {
        let cpu = candle_core::Device::Cpu;
        let device = device.as_candle().unwrap_or(&cpu);
        let map = if crate::weights::gguf::borrows(device) {
            let (path, file, on) = (&self.path, &self.file, self.map_weights);
            self.map
                .get_or_insert_with(|| crate::weights::gguf::map_for(path, file, on))
                .clone()
        } else {
            None
        };
        let read = match map {
            Some(map) => self.content.tensor_mapped(&map, name, device).inspect(|q| {
                if stays_mapped(q) {
                    self.mapped_bytes = self.mapped_bytes.saturating_add(q.storage_size_in_bytes() as u64);
                }
            }),
            None => self.content.tensor(&mut self.file, name, device),
        };
        read.map_err(|e| Error::format(&self.path, format!("{name}: {e}")))
    }

    /// A tensor read from the file into memory of its own, on the CPU, for a dense weight: the map is not needed.
    fn qtensor_read(&mut self, name: &str) -> Result<QTensor> {
        self.content
            .tensor(&mut self.file, name, &candle_core::Device::Cpu)
            .map_err(|e| Error::format(&self.path, format!("{name}: {e}")))
    }

    /// A tensor dequantized to f32, reshaped to `dims` when given.
    fn dense(&mut self, name: &str, dims: Option<&[usize]>) -> Result<Tensor> {
        let q = self.qtensor_read(name)?;
        let t = q.dequantize(&candle_core::Device::Cpu).map_err(|e| self.fail(e))?;
        let t = Tensor::from_candle(t)
            .and_then(|t| t.to_device(&self.device))
            .map_err(|e| self.fail(e))?;
        match dims {
            Some(dims) => t.reshape(dims).op(OP, &[(name, &t)]),
            None => Ok(t),
        }
    }

    /// A tensor dequantized to f32 on `device`, reshaped to `dims`.
    fn dense_on(&mut self, name: &str, dims: &[usize], device: &Device) -> Result<Tensor> {
        let t = self.dense(name, Some(dims))?;
        t.to_device(device).op(OP, &[(name, &t)])
    }

    fn linear(&mut self, name: &str) -> Result<Linear> {
        let q = self.qtensor_on(name, &self.device.clone())?;
        let w = QMatMul::from_qtensor(q).map_err(|e| self.fail(e))?;
        Ok(Linear::new(
            LinearWeight::from_qmatmul(w).map_err(|e| self.fail(e))?,
            None,
        ))
    }

    /// A `(experts, out, in)` tensor whole on `device`, for candle's indexed matmul.
    fn stacked(&mut self, name: &str, device: &Device) -> Result<QMatMul> {
        let q = self.qtensor_on(name, device)?;
        QMatMul::from_qtensor(q).map_err(|e| self.fail(e))
    }

    /// The number of experts of the stacked `gate`, `up` (each `(experts, width, d)`) and `down` (`(experts, d, width)`)
    /// tensors of block `block`: a file whose three do not fit each other is refused, and its router is loaded with a
    /// row for each of them, since the products take the router's choices as they come.
    fn experts(&self, block: usize, [gate, up, down]: [&QMatMul; 3], d: usize) -> Result<usize> {
        let dims = |m: &QMatMul| match m {
            QMatMul::QTensor(q) => q.shape().dims().to_vec(),
            QMatMul::Tensor(t) | QMatMul::TensorF16(t) => t.dims().to_vec(),
        };
        let (gate, up, down) = (dims(gate), dims(up), dims(down));
        match gate[..] {
            [experts, width, to] if to == d && up == gate && down == [experts, d, width] => Ok(experts),
            _ => Err(self.fail(format!(
                "block {block}'s experts are {gate:?}, {up:?} and {down:?}, for rows of {d}"
            ))),
        }
    }

    /// What stands before block `il`'s mixer (`attn`) or its experts (`ffn`).
    fn before(&mut self, il: usize, block: &str, hyper: &Hyper) -> Result<Before> {
        if self.arch == Arch::Qwen4 {
            return Ok(Before::Hyper(self.hyper(&format!("blk.{il}.hc_{block}"), hyper)?));
        }
        let name = match block {
            "attn" => "attn_norm",
            _ => "post_attention_norm",
        };
        self.norm(&format!("blk.{il}.{name}.weight"), hyper)
    }

    fn norm(&mut self, name: &str, hyper: &Hyper) -> Result<Before> {
        Ok(Before::Norm {
            weight: self.dense(name, Some(&[1, hyper.d]))?,
            eps: hyper.eps,
        })
    }

    fn hyper(&mut self, prefix: &str, sizes: &Hyper) -> Result<HyperConnection> {
        let &Hyper { hc, d, low_rank, eps } = sizes;
        let (norm, down, up) = if prefix.ends_with(".nextn") {
            (
                format!("{prefix}.hc_head_norm.weight"),
                format!("{prefix}.hc_head_down.weight"),
                format!("{prefix}.hc_head_up.weight"),
            )
        } else if prefix == "output" {
            (
                "output_hc_norm.weight".to_string(),
                "output_hc_down.weight".to_string(),
                "output_hc_up.weight".to_string(),
            )
        } else {
            (
                format!("{prefix}_norm.weight"),
                format!("{prefix}_down_inject.weight"),
                format!("{prefix}_up.weight"),
            )
        };
        Ok(HyperConnection {
            norm: self.dense(&norm, Some(&[hc, d]))?,
            down_inject: self.linear(&down)?,
            up: self.linear(&up)?,
            low_rank,
            eps,
        })
    }
}

/// The residual's sizes: `hc` streams of `d`.
struct Hyper {
    hc: usize,
    d: usize,
    low_rank: usize,
    eps: f64,
}

/// Whether `q` holds its blocks in the file's map for the model's life: a quantized tensor whose storage is a window of
/// it. An f32, f16 or bf16 one is dequantized by `QMatMul` into memory of its own and its borrow dropped; a window not
/// aligned for its block type was copied by candle.
fn stays_mapped(q: &QTensor) -> bool {
    use candle_core::quantized::GgmlDType;
    !matches!(q.dtype(), GgmlDType::F32 | GgmlDType::F16 | GgmlDType::BF16) && q.is_mapped()
}

/// A metadata integer of any width and sign, when it is one and not negative.
fn int(v: &Value) -> Option<u64> {
    match *v {
        Value::U8(n) => Some(n.into()),
        Value::U16(n) => Some(n.into()),
        Value::U32(n) => Some(n.into()),
        Value::U64(n) => Some(n),
        Value::I8(n) => u64::try_from(n).ok(),
        Value::I16(n) => u64::try_from(n).ok(),
        Value::I32(n) => u64::try_from(n).ok(),
        Value::I64(n) => u64::try_from(n).ok(),
        _ => None,
    }
}

/// A layer's token mixer. Each is boxed: attention and the delta net differ in size, and both are large beside a box.
#[derive(Debug, Clone)]
pub enum Mixer {
    Linear(Box<GatedDeltaNet>),
    Full(Box<Attention>),
}

/// One decoder layer.
#[derive(Debug, Clone)]
pub struct Layer {
    /// Where the layer's weights and state are: the main device, or a second GPU holding the first layers whole.
    pub device: Device,
    pub ple: Option<Ple>,
    pub mixer_hc: Before,
    pub mixer: Mixer,
    pub ffn_hc: Before,
    pub moe: Moe,
}

/// The per-layer n-gram embedding's table and which of its rows a token reads.
pub struct Engram {
    pub table: EngramTable,
    pub hash: NgramHash,
}

/// The model as loaded.
pub struct Qwen4 {
    pub embed: EngramTable,
    /// None for Qwen3.5's.
    pub engram: Option<Engram>,
    /// The rotation's frequencies, and the sections an image's three-part positions turn.
    pub rope: Rope,
    /// The token that stands for an image's, which the n-gram lookups hash (`ple.image_token_id`); none in a file that
    /// names none, whose model takes no images.
    pub image_token: Option<u32>,
    /// Whether the file has the sections by which an image's positions turn.
    pub(super) turns_images: bool,
    pub layers: Vec<Layer>,
    pub head_hc: Before,
    pub output: Linear,
    /// The multi-token prediction block, where the placement loads it.
    pub mtp: Option<Mtp>,
    /// The attention caches' element type.
    pub kv_cache: DType,
    pub hc: usize,
    pub d: usize,
    /// Where the dense weights, the state and the residual are.
    pub device: Device,
    /// The longest piece a prompt is run in (0 for no limit).
    pub prefill_chunk: usize,
    /// A decode step's CPU work (the experts held there beside a GPU, or the whole step on a CPU alone) runs on this
    /// pool's few threads (see [`Placement::decode_threads`]); prompts on the global pool.
    pub decode_pool: Option<std::sync::Arc<rayon::ThreadPool>>,
    /// The threads of [`Self::decode_pool`], for layers moved to RAM later ([`Self::make_room`]).
    decode_threads: usize,
    /// The body, its tensors' places in the file kept and its metadata dropped, to read a layer's experts from again.
    body: Gguf,
    /// The layers whose experts went to RAM since the load, in the order they went ([`Self::make_room`]).
    aside: Vec<usize>,
    /// The layers, from the first, that the plan had no room for.
    planned_aside: usize,
    /// What a step takes on a GPU beyond what the model holds there ([`super::placement::working_bytes`]).
    work: u64,
    /// The plan's ([`PlacementConfig::reserve`]).
    reserve: u64,
    /// By GPU, what the model holds there besides the layers' experts: the other weights, the caches and the states.
    besides: Vec<(Device, u64)>,
}

/// How much more than its steps need a GPU has free before a layer the plan had no room for goes to it.
const SETTLED: u64 = 1 << 30;

/// What must be free of a GPU for the last of the layers `aside` (each one's experts' bytes, and whether the plan had no
/// room for it) to go back to it, its steps taking `work`: its own bytes and, while others stay in RAM, the `copied` bytes
/// of one copied up for a prompt; or, for those the plan had there, room for them all, which needs no such copy once they
/// are back. A layer the plan had no room for needs [`SETTLED`] more, so that it does not come and go with the plan's own
/// reserve.
fn room_to_return(aside: &[(u64, bool)], copied: u64, work: u64) -> u64 {
    let Some((&(next, unplanned), rest)) = aside.split_last() else {
        return 0;
    };
    let with_a_copy = next + if rest.is_empty() { 0 } else { copied };
    if unplanned {
        return with_a_copy + work + SETTLED;
    }
    let all: u64 = aside
        .iter()
        .filter(|(_, unplanned)| !unplanned)
        .map(|(bytes, _)| bytes)
        .sum();
    let stay = aside.iter().any(|(_, unplanned)| *unplanned);
    with_a_copy.min(all + if stay { copied } else { 0 }) + work
}

/// What the model holds on one GPU ([`Qwen4::gpus`]).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct GpuUse {
    /// Its name (`cuda:0`).
    pub device: String,
    /// The weights, the experts among them, the caches and the states of every context.
    pub bytes: u64,
    /// What moving experts to RAM could free there for another model.
    pub movable: u64,
    /// What its own steps need free there beside that ([`Qwen4::own_room`]).
    pub steps: u64,
    /// What must be free there for the next layer's experts to come back ([`Qwen4::back_room`]).
    pub back: u64,
}

/// `device`'s free memory once its work is done and what was dropped is given back.
fn free_on(device: &Device) -> Result<u64> {
    device.synchronize().op(OP, &[])?;
    let free = crate::device::gpu_memory(device).and_then(|m| m.available_bytes);
    free.ok_or_else(|| Error::Device("the GPU's free memory is not known".to_string()))
}

/// A pool of `threads` for a decode step's CPU work; none for 0.
fn decode_pool(threads: usize) -> Result<Option<Arc<rayon::ThreadPool>>> {
    if threads == 0 {
        return Ok(None);
    }
    let pool = rayon::ThreadPoolBuilder::new()
        .num_threads(threads)
        .thread_name(|i| format!("qwen4-decode-{i}"))
        .build()
        .map_err(|e| Error::op(OP, &[], e.to_string()))?;
    Ok(Some(Arc::new(pool)))
}

/// Where a load puts the weights.
#[derive(Debug, Clone)]
pub struct Placement {
    /// The dense weights, the state and the activations; the routed experts of the layers not on the CPU.
    pub device: Device,
    /// The layers, from the first, whose routed experts stay on the CPU (all of them when `device` is the CPU).
    pub cpu_expert_layers: usize,
    /// Bytes of RAM for the engram's row cache; 0 for none (the rows then come from the file, through the page cache).
    pub engram_cache: usize,
    /// The threads a decode step's CPU work runs on (the experts held there beside a GPU, or the whole step on a CPU
    /// alone); 0 for the global pool. A decode step's products are memory-bound products of a few rows, whose
    /// bandwidth a few threads use up, and waking more costs more than they add: here, beside a GPU, 67 tok/s on 6
    /// threads and 43 on all 24; on the CPU alone 64-65 ms a token on 6 and 68 on the 12 cores. A prompt uses all.
    pub decode_threads: usize,
    /// A second GPU holding the first `n` layers whole (their weights, experts and state): `(device, n)`. The
    /// residual then crosses between the GPUs once a forward pass, where a second GPU holding only experts has it
    /// cross twice a layer.
    pub split: Option<(Device, usize)>,
    /// Whether to load the multi-token prediction block (on `device`, its experts too unless every layer's are on the
    /// CPU), to draft tokens ([`super::mtp`]).
    pub mtp: bool,
    /// The attention caches' element type (f32 on the CPU; f16 on a GPU halves them).
    pub kv_cache: DType,
    /// Whether the attention layers run QSA's indexer (the model's sparse attention past about 2048 positions);
    /// without it they attend to every position (to compare).
    pub qsa: bool,
    /// Whether the CPU's and Metal's quantized tensors are mapped from the body rather than copied (`ml@map-weights`, on
    /// Unix).
    pub map_weights: bool,
}

/// A quarter of the logical CPUs, at least one: about where a decode step's expert products use up the memory's
/// bandwidth.
pub fn default_decode_threads() -> usize {
    std::thread::available_parallelism().map_or(4, |n| n.get()).div_ceil(4)
}

impl Placement {
    /// Everything on the CPU.
    pub fn cpu() -> Self {
        Placement {
            device: Device::Cpu,
            cpu_expert_layers: usize::MAX,
            engram_cache: 0,
            decode_threads: default_decode_threads(),
            split: None,
            mtp: false,
            kv_cache: DType::F32,
            qsa: true,
            map_weights: true,
        }
    }
}

/// A layer's state between calls.
#[derive(Debug, Clone)]
pub enum MixerState {
    Linear(DeltaState),
    Full(AttentionState),
}

/// One sequence's state: the n-gram history, the PLE convolution's rows, each layer's recurrent state or cache.
#[derive(Debug, Clone)]
pub struct Qwen4State {
    /// The tokens run: the next one's place in the caches. Its position is [`Images::at`] that.
    pub len: usize,
    /// The images among them, the last perhaps not run whole.
    pub images: Images,
    pub history: NgramHistory,
    pub ple: Vec<Option<PleState>>,
    pub mixers: Vec<MixerState>,
    /// What the last recorded call ([`Qwen4::forward_checked`]) leaves to step back to after any of its tokens.
    pub checkpoint: Option<Checkpoint>,
}

/// A recorded call's way back: the history before it and its tokens, and each layer's trail.
#[derive(Debug, Clone)]
pub struct Checkpoint {
    /// [`Qwen4State::len`] before it.
    pub len: usize,
    pub tokens: Vec<u32>,
    pub history: NgramHistory,
    /// The PLE convolution's rows before the call and the call's own.
    pub ple: Vec<Option<Tensor>>,
    pub mixers: Vec<MixerTrail>,
}

/// A layer's part of a [`Checkpoint`].
#[derive(Debug, Clone)]
pub enum MixerTrail {
    Linear(super::delta_net::DeltaTrail),
    /// The cache's length before the call, and its indexer's rows (QSA).
    Full(usize, Option<Tensor>),
}

impl Qwen4 {
    /// Loads the body `body` (the first shard) and the engram from `engram` (the second; Qwen3.5's has none), on the CPU.
    pub fn load(body: &Path, engram: Option<&Path>) -> Result<Self> {
        Self::load_on(body, engram, &Placement::cpu())
    }

    /// [`Self::load`], with the weights where `placement` says.
    pub fn load_on(body: &Path, engram: Option<&Path>, placement: &Placement) -> Result<Self> {
        let mut g = Gguf::open(body, &placement.device, placement.map_weights)?;
        let d = g.usize("embedding_length")?;
        let qwen4 = g.arch == Arch::Qwen4;
        let (hc, low_rank) = match qwen4 {
            true => (
                g.usize("hyper_connection.count")?,
                g.usize("hyper_connection.low_rank")?,
            ),
            false => (1, 0),
        };
        let eps = g.f64("attention.layer_norm_rms_epsilon")?;
        let sizes = Hyper { hc, d, low_rank, eps };
        let n_layers = g.usize("block_count")? - g.usize("nextn_predict_layers").unwrap_or(0);
        let interval = g.usize("full_attention_interval").unwrap_or(4);
        let recurrent = g.arch.recurrent(&g.content, n_layers, interval);
        let mut ple_layers: Vec<usize> = Vec::new();
        let engram = match (qwen4, engram) {
            (true, Some(file)) => {
                ple_layers.extend(g.u64s("ple.layers")?.into_iter().map(|l| l as usize));
                let hash = NgramHash {
                    ngram_size: g.usize("ple.ngram_size")?,
                    heads_per_ngram: g.usize("ple.heads_per_ngram")?,
                    multipliers: g.u64s("ple.layer_multipliers")?,
                    head_offsets: g.u64s("ple.head_offsets")?,
                    head_sizes: g.u64s("ple.head_vocab_sizes")?,
                    eos: g.usize("ple.eos_token_id")? as u32,
                };
                hash.validate().map_err(|e| g.fail(e))?;
                let table = EngramTable::open(file)?.with_cache(placement.engram_cache);
                Some(Engram { table, hash })
            }
            (true, None) => return Err(g.fail("Qwen4 needs its second file, the engram")),
            (false, _) => None,
        };
        let (k_heads, v_heads, state) = (
            g.usize("ssm.group_count")?,
            g.usize("ssm.time_step_rank")?,
            g.usize("ssm.state_size")?,
        );
        let (heads, kv_heads, head_dim) = (
            g.usize("attention.head_count")?,
            g.usize("attention.head_count_kv")?,
            g.usize("attention.key_length")?,
        );
        let (rope_dims, rope_theta) = (g.usize("rope.dimension_count")?, g.f64("rope.freq_base")?);
        // a fourth section, for models with one more part, is 0
        let sections = g.u64s("rope.dimension_sections").ok();
        let turns_images = sections.is_some();
        // a file without them is text's alone, all of whose dims turn by the one position
        let sections = sections.unwrap_or_else(|| vec![rope_dims as u64 / 2, 0, 0]);
        let [time, row, column] = match sections.get(..3) {
            Some(s) if s.iter().sum::<u64>() as usize == rope_dims / 2 => [s[0], s[1], s[2]].map(|n| n as usize),
            _ => return Err(g.fail(format!("rope sections {sections:?} for {rope_dims} dims"))),
        };
        // QSA: the indexer's sizes, and each layer's block (0 for none).
        let index_heads = g.usize("attention.indexer.head_count").unwrap_or(0);
        let index_dim = g.usize("attention.indexer.key_length").unwrap_or(0);
        let index_top_k = g.usize("attention.indexer.top_k").unwrap_or(0);
        let compress = g.u64s("attention.compress_ratios").unwrap_or_default();
        if rope_dims > head_dim || (index_heads > 0 && rope_dims > index_dim) {
            return Err(g.fail(format!(
                "{rope_dims} dims turn, of keys of {head_dim} and an indexer's of {index_dim}"
            )));
        }
        let top_k = g.usize("expert_used_count")?;

        // The MTP block's layer is loaded as the layers are, on the main device, after them.
        let nextn = if placement.mtp && qwen4 {
            g.usize("nextn_predict_layers").unwrap_or(0)
        } else {
            0
        };
        if placement.mtp && qwen4 && nextn != 1 {
            return Err(g.fail(format!("{nextn} MTP blocks: one is supported")));
        }
        let mut layers = Vec::with_capacity(n_layers + nextn);
        for il in 0..n_layers + nextn {
            let p = |name: &str| format!("blk.{il}.{name}");
            // The layer's device: the second GPU for the first layers of a split, else the main device.
            let split = placement.split.as_ref().filter(|(_, n)| il < *n);
            let layer_device = split.map_or_else(|| placement.device.clone(), |(d, _)| d.clone());
            g.device = layer_device.clone();
            let ple = match &engram {
                Some(engram) if ple_layers.contains(&il) => Some(Ple {
                    key: g.linear(&p("ple_key.weight"))?,
                    value: g.linear(&p("ple_value.weight"))?,
                    norm_key: g.dense(&p("ple_norm_key.weight"), Some(&[hc, d]))?,
                    norm_query: g.dense(&p("ple_norm_query.weight"), Some(&[hc, d]))?,
                    norm_conv: g.dense(&p("ple_norm_conv.weight"), Some(&[hc, d]))?,
                    conv: g.dense(&p("ple_conv1d.weight"), None)?,
                    dilation: engram.hash.ngram_size,
                    eps,
                }),
                _ => None,
            };
            let mixer = if recurrent.get(il).copied().unwrap_or(false) {
                Mixer::Linear(Box::new(GatedDeltaNet {
                    project: if qwen4 {
                        Projections::Joined {
                            qkvz: g.linear(&p("attn_qkv_gate.weight"))?,
                            beta_alpha: g.linear(&p("ssm_beta_alpha.weight"))?,
                        }
                    } else {
                        Projections::Apart {
                            qkv: g.linear(&p("attn_qkv.weight"))?,
                            z: g.linear(&p("attn_gate.weight"))?,
                            beta: g.linear(&p("ssm_beta.weight"))?,
                            alpha: g.linear(&p("ssm_alpha.weight"))?,
                        }
                    },
                    gate_silu: !qwen4,
                    conv: g.dense(&p("ssm_conv1d.weight"), None)?,
                    dt_bias: g.dense(&p("ssm_dt.bias"), None)?,
                    a: g.dense(&p("ssm_a"), None)?,
                    norm: g.dense(&p("ssm_norm.weight"), None)?,
                    out: g.linear(&p("ssm_out.weight"))?,
                    k_heads,
                    v_heads,
                    head_dim: state,
                    eps,
                }))
            } else {
                Mixer::Full(Box::new(Attention {
                    q: g.linear(&p("attn_q.weight"))?,
                    k: g.linear(&p("attn_k.weight"))?,
                    v: g.linear(&p("attn_v.weight"))?,
                    q_norm: g.dense(&p("attn_q_norm.weight"), Some(&[head_dim]))?,
                    k_norm: g.dense(&p("attn_k_norm.weight"), Some(&[head_dim]))?,
                    o: g.linear(&p("attn_output.weight"))?,
                    heads,
                    kv_heads,
                    head_dim,
                    rope_dims,
                    inv_freq: Attention::inv_freq(rope_dims, rope_theta, &layer_device)?,
                    eps,
                    indexer: match compress.get(il).copied().unwrap_or(0) as usize {
                        block
                            if block > 0 && placement.qsa && index_heads > 0 && g.has(&p("indexer.q_proj.weight")) =>
                        {
                            Some(Indexer {
                                q: g.linear(&p("indexer.q_proj.weight"))?,
                                k: g.linear(&p("indexer.k_proj.weight"))?,
                                q_norm: g.dense(&p("indexer.q_norm.weight"), Some(&[index_dim]))?,
                                k_norm: g.dense(&p("indexer.k_norm.weight"), Some(&[index_dim]))?,
                                heads: index_heads,
                                dim: index_dim,
                                rope_dims,
                                inv_freq: Attention::inv_freq(rope_dims, rope_theta, &layer_device)?,
                                block,
                                top_k: index_top_k,
                                eps,
                            })
                        }
                        _ => None,
                    },
                }))
            };
            // The layers the main device has no room for hold their experts on the expert device (a second GPU), or
            // on the CPU.
            let at = if placement.device.is_cpu() || il < placement.cpu_expert_layers {
                Device::Cpu
            } else {
                layer_device.clone()
            };
            let on_cpu = at.is_cpu();
            let (gate, up, down) = (
                g.stacked(&p("ffn_gate_exps.weight"), &at)?,
                g.stacked(&p("ffn_up_exps.weight"), &at)?,
                g.stacked(&p("ffn_down_exps.weight"), &at)?,
            );
            let routes = [g.experts(il, [&gate, &up, &down], d)?, d];
            let experts = Experts::Stacked { gate, up, down, on_cpu };
            let moe = Moe {
                router: g.dense(&p("ffn_gate_inp.weight"), Some(&routes))?,
                // A copy on the CPU for experts there: a decode step routes on the host's copy of its input.
                router_host: if on_cpu && !placement.device.is_cpu() {
                    Some(Linear::dense(
                        g.dense_on(&p("ffn_gate_inp.weight"), &routes, &Device::Cpu)?,
                        None,
                    ))
                } else {
                    None
                },
                experts,
                top_k,
                shared: Expert {
                    gate: g.linear(&p("ffn_gate_shexp.weight"))?,
                    up: g.linear(&p("ffn_up_shexp.weight"))?,
                    down: g.linear(&p("ffn_down_shexp.weight"))?,
                },
                shared_gate: g.dense(&p("ffn_gate_inp_shexp.weight"), None)?,
            };
            layers.push(Layer {
                device: layer_device,
                ple,
                mixer_hc: g.before(il, "attn", &sizes)?,
                mixer,
                ffn_hc: g.before(il, "ffn", &sizes)?,
                moe,
            });
        }
        g.device = placement.device.clone();
        let mtp = if nextn == 1 {
            let layer = layers.pop().ok_or_else(|| g.fail("no MTP layer"))?;
            let p = |name: &str| format!("blk.{n_layers}.nextn.{name}");
            Some(Mtp {
                layer,
                eh_proj: g.linear(&p("eh_proj.weight"))?,
                enorm: g.dense(&p("enorm.weight"), None)?,
                hnorm: g.dense(&p("hnorm.weight"), None)?,
                head_hc: g.hyper(&format!("blk.{n_layers}.nextn"), &sizes)?,
                eps,
            })
        } else {
            None
        };
        let head_hc = match qwen4 {
            true => Before::Hyper(g.hyper("output", &sizes)?),
            false => g.norm("output_norm.weight", &sizes)?,
        };
        let output = g.linear("output.weight")?;
        let mut model = Qwen4 {
            // from the file the header and the map are (the plan above read a header of its own, by path, first)
            embed: EngramTable::from_content(
                body,
                g.file.try_clone().map_err(|source| Error::Io {
                    path: body.to_path_buf(),
                    source,
                })?,
                &g.content,
                "token_embd.weight",
            )?,
            engram,
            rope: Rope::new(rope_dims, rope_theta, [time, row, column]),
            turns_images,
            image_token: g
                .usize("ple.image_token_id")
                .ok()
                .filter(|_| turns_images)
                .map(|t| t as u32),
            head_hc,
            output,
            mtp,
            kv_cache: placement.kv_cache,
            layers,
            hc,
            d,
            device: placement.device.clone(),
            prefill_chunk: 0,
            decode_pool: match placement.cpu_expert_layers {
                0 => None,
                _ => decode_pool(placement.decode_threads)?,
            },
            decode_threads: placement.decode_threads,
            aside: Vec::new(),
            planned_aside: 0,
            work: 0,
            reserve: 0,
            besides: Vec::new(),
            body: g,
        };
        // its tokenizer, which the caller reads apart
        model.body.content.metadata.clear();
        Ok(model)
    }

    /// A sequence's state before any token, for at most `max_len` positions.
    pub fn state(&self, max_len: usize) -> Result<Qwen4State> {
        let mut ple = Vec::with_capacity(self.layers.len());
        let mut mixers = Vec::with_capacity(self.layers.len());
        for layer in &self.layers {
            ple.push(match &layer.ple {
                Some(p) => Some(p.state(&layer.device)?),
                None => None,
            });
            mixers.push(match &layer.mixer {
                Mixer::Linear(net) => MixerState::Linear(net.state(&layer.device)?),
                Mixer::Full(attn) => MixerState::Full(attn.state(max_len, &layer.device, self.kv_cache)?),
            });
        }
        Ok(Qwen4State {
            len: 0,
            images: Images::default(),
            history: NgramHistory::new(),
            ple,
            mixers,
            checkpoint: None,
        })
    }

    /// The logits `(vocab,)` after `tokens`, which follow the state's.
    pub fn forward(&self, tokens: &[u32], state: &mut Qwen4State) -> Result<Vec<f32>> {
        self.forward_images(tokens, &[], state)
    }

    /// [`Self::forward`] of `tokens` with `images` among them, by their places in the sequence.
    pub fn forward_images(&self, tokens: &[u32], images: &[ImageSpan], state: &mut Qwen4State) -> Result<Vec<f32>> {
        let chunk = if self.prefill_chunk == 0 {
            tokens.len().max(1)
        } else {
            self.prefill_chunk
        };
        if images.is_empty() {
            if let Some(split) = self.pipeline_split(tokens.len()) {
                let logits = self.pipeline(tokens, state, split)?;
                return (|| logits.squeeze(0)?.to_vec1::<f32>())().op(OP, &[("logits", &logits)]);
            }
        }
        let mut logits = Vec::new();
        for piece in tokens.chunks(chunk) {
            logits = self.on_pool(piece.len(), || {
                self.forward_images_traced(piece, images, state, &mut |_, _| {})
            })?;
        }
        Ok(logits)
    }

    /// `run` on the decode pool for a decode step's few tokens, where there is one; else on the caller's pool.
    fn on_pool<R: Send>(&self, tokens: usize, run: impl FnOnce() -> R + Send) -> R {
        match &self.decode_pool {
            Some(pool) if tokens < super::moe::GROUPED_FROM => pool.install(run),
            _ => run(),
        }
    }

    /// Loads with the placement `config` plans for this device and model (plans/archive/Qwen4-Local.md §5): the device by its
    /// name, its free memory, the model's sizes from the body's header. Gives the plan too, to show.
    pub fn load_with(
        body: &Path,
        engram: Option<&Path>,
        config: &PlacementConfig,
        map_weights: bool,
    ) -> Result<(Self, Plan)> {
        let (device, second, plan) = Self::planned(body, config)?;
        let kv_cache = config.kv_cache.dtype(!device.is_cpu())?;
        let placement = Placement {
            device,
            cpu_expert_layers: plan.cpu_expert_layers,
            engram_cache: config.engram_cache as usize,
            // held to this machine's CPUs (a setting from a larger one); 0 is all of them
            decode_threads: config
                .cpu_decode_threads
                .map(|n| n.min(std::thread::available_parallelism().map_or(n, |cpus| cpus.get())))
                .unwrap_or_else(default_decode_threads),
            split: second
                .filter(|_| plan.second_layers > 0)
                .map(|d| (d, plan.second_layers)),
            mtp: config.mtp,
            kv_cache,
            qsa: true,
            map_weights,
        };
        let mut model = Self::load_on(body, engram, &placement)?;
        model.prefill_chunk = config.prefill_chunk;
        model.reserve = config.reserve;
        model.work = super::placement::working_bytes(config, plan.contexts);
        if !model.device.is_cpu() {
            let besides = plan.besides_experts(model.work, model.layers.iter().map(|l| l.moe.experts.bytes()));
            model.besides.push((model.device.clone(), besides.0));
            if let Some((second, _)) = &placement.split {
                model.besides.push((second.clone(), besides.1));
            }
            if config.cpu_expert_layers.is_none() {
                // those the plan had no room for go to the GPU too, the last first, where there is room later
                model.aside = (0..plan.cpu_expert_layers).collect();
                model.planned_aside = plan.cpu_expert_layers;
            }
        }
        Ok((model, plan))
    }

    /// The plan `config` gives the body `body` on this machine now, without loading it (the Built-in page's preview):
    /// as [`Self::load_with`] plans, the devices opened and their free memory read.
    pub fn plan_for(body: &Path, config: &PlacementConfig) -> Result<Plan> {
        Self::plan_with(ModelSizes::read(body)?, config)
    }

    /// [`Self::plan_for`] of a body whose sizes were read already.
    pub fn plan_with(sizes: ModelSizes, config: &PlacementConfig) -> Result<Plan> {
        Self::placed(sizes, config).map(|(_, _, plan)| plan)
    }

    /// The device, the second GPU where the plan puts layers there, and the plan of `config` for the body `body`.
    fn planned(body: &Path, config: &PlacementConfig) -> Result<(Device, Option<Device>, Plan)> {
        Self::placed(ModelSizes::read(body)?, config)
    }

    /// [`Self::planned`] of a body's sizes.
    fn placed(mut sizes: ModelSizes, config: &PlacementConfig) -> Result<(Device, Option<Device>, Plan)> {
        let free_of = |device: &Device| {
            let free = crate::device::gpu_memory(device).and_then(|m| m.available_bytes)?;
            Some(config.left_of(&crate::device::device_name(device), free))
        };
        use moqui_ml_meta::device::DeviceKind;
        let kind = DeviceKind::parse(&config.device).map_err(|e| Error::Device(e.to_string()))?;
        let device = crate::device::device(kind)?;
        // A second GPU for the first layers, where the config names one.
        let second = match &config.second_device {
            Some(name) if !device.is_cpu() => {
                let kind = DeviceKind::parse(name).map_err(|e| Error::Device(e.to_string()))?;
                match crate::device::device(kind) {
                    Ok(other)
                        if (device.is_vulkan() || other.is_vulkan())
                            && (!device.is_vulkan() || !other.is_vulkan() || device.same_device(&other)) =>
                    {
                        return Err(Error::Device("a Vulkan split needs two different Vulkan GPUs".into()));
                    }
                    Ok(other) => Some(other),
                    Err(e) if config.auto_vulkan_second => {
                        tracing::warn!("Qwen4 could not open {name} for automatic placement: {e}");
                        None
                    }
                    Err(e) => return Err(e),
                }
            }
            _ => None,
        };
        if !device.is_cuda() {
            // Only CUDA copies experts held on the CPU up for a prompt (the grouped GEMM); elsewhere they always run
            // the prompt on the CPU.
            sizes.cpu_prompts.fill(true);
        }
        let plan = if device.is_cpu() {
            // the caches in RAM, one context unless the config says more
            let contexts = config.contexts.unwrap_or(1).max(1);
            Plan {
                layers: sizes.experts.len(),
                cpu_expert_layers: sizes.experts.len(),
                budget: 0,
                fixed: 0,
                device_experts: 0,
                host_experts: sizes.experts.iter().sum(),
                prompt_copy: 0,
                second_layers: 0,
                second_used: 0,
                second_budget: 0,
                contexts,
                contexts_chosen: false,
                cache: (sizes.kv_per_token + sizes.layer_index_per_token.iter().sum::<u64>())
                    * config.context as u64
                    * contexts as u64,
                reserve_others: 0,
                contexts_limit: None,
                vision: None,
            }
        } else {
            let free = free_of(&device);
            match &second {
                Some(s) => {
                    let second_free = free_of(s);
                    Plan::split(config, &sizes, free, second_free)?
                }
                // Metal's memory is the system's, as an integrated GPU's on Vulkan is where its heap is the system's RAM
                // (not a carve-out of it); an override of the experts' placement is planned as on any GPU.
                None if shares_system_memory(&device) && config.cpu_expert_layers.is_none() => {
                    let available = crate::hardware::memory().available_bytes;
                    let plan = match Plan::shared(config, &sizes, free, available) {
                        Ok(plan) => plan,
                        // On Vulkan, the experts that do not fit on the GPU go to the CPU as beside a discrete one.
                        Err(e) if device.is_vulkan() => {
                            tracing::info!(
                                "Qwen4 does not fit whole on {}: {e}",
                                crate::device::device_name(&device)
                            );
                            Plan::new(config, &sizes, free)?
                        }
                        Err(e) => return Err(e),
                    };
                    let need = plan.fixed + plan.device_experts;
                    if available.is_some_and(|a| need > a) {
                        tracing::warn!(
                            "Qwen4 takes {:.1} GB of memory, more than the {:.1} GB the system has available: other \
                             programs' memory is compressed or swapped for it",
                            need as f64 / (1u64 << 30) as f64,
                            available.unwrap_or(0) as f64 / (1u64 << 30) as f64
                        );
                    }
                    plan
                }
                None => Plan::new(config, &sizes, free)?,
            }
        };
        let plan = plan.with_vision(config, &sizes, shares_system_memory(&device));
        Ok((device, second, plan))
    }

    /// Moves layers' experts from `device`, the first that has any and on, to RAM until `need` bytes of its memory are
    /// free: for an image's encoding, or another model's load with [`Self::own_room`] beside it. [`Self::move_back`]
    /// undoes it. Gives how many moved.
    ///
    /// # Errors
    ///
    /// Moving all of them would not free as much, or the body does not read: those moved before stay moved.
    pub fn make_room(&mut self, device: &Device, need: u64) -> Result<usize> {
        // nothing moves for room there is not
        let before = free_on(device)?;
        let most = before + self.movable(device);
        if most < need {
            let gib = |b: u64| b as f64 / (1u64 << 30) as f64;
            return Err(Error::Device(format!(
                "{:.1} GB of the GPU are needed, which would have {:.1} with all the experts in RAM",
                gib(need),
                gib(most)
            )));
        }
        let (mut moved, mut freed) = (0, 0);
        // Vulkan may give memory back later than it is dropped: no more moves there than what is short
        while free_on(device)? < need && !(device.is_vulkan() && before + freed >= need) {
            let next = self
                .layers
                .iter()
                .position(|l| l.moe.experts.on_gpu() && l.device.same_device(device))
                .ok_or_else(|| {
                    Error::Device(format!(
                        "the GPU has no {:.1} GB free",
                        need as f64 / (1u64 << 30) as f64
                    ))
                })?;
            freed += self.layers[next].moe.experts.bytes();
            self.place_experts(next, &Device::Cpu)?;
            moved += 1;
        }
        Ok(moved)
    }

    /// The layer whose experts are to come back to `device` next, and what must be free there for them ([`room_to_return`]).
    fn back_room(&self, device: &Device) -> Option<(usize, u64)> {
        let on = |il: &&usize| self.layers[**il].device.same_device(device);
        let there: Vec<usize> = self.aside.iter().filter(on).copied().collect();
        let bytes = |il: &usize| (self.layers[*il].moe.experts.bytes(), *il < self.planned_aside);
        let aside: Vec<(u64, bool)> = there.iter().map(bytes).collect();
        let copied = self.own_room(device).saturating_sub(self.work + self.reserve);
        // the run's own memory is taken by now, so it is not free besides
        let work = self.work.saturating_sub(super::placement::RUNTIME);
        Some((*there.last()?, room_to_return(&aside, copied, work)))
    }

    /// The experts that went to RAM last back on their GPU `on`, where that leaves `keep` bytes beside what
    /// [`GpuUse::back`] says free; the layer, or `None` where there is no such room or nothing is in RAM.
    ///
    /// # Errors
    ///
    /// The body does not read or the GPU does not take them: the layer stays in RAM.
    pub fn move_back(&mut self, on: &Device, keep: u64) -> Result<Option<usize>> {
        let Some((il, room)) = self.back_room(on) else {
            return Ok(None);
        };
        if free_on(on)? < room.saturating_add(keep) {
            return Ok(None);
        }
        self.place_experts(il, on)?;
        Ok(Some(il))
    }

    /// The bytes of the experts `device` holds, which [`Self::make_room`] can free; none on a GPU whose memory is the
    /// system's.
    pub fn movable(&self, device: &Device) -> u64 {
        if shares_system_memory(device) {
            return 0;
        }
        let there = self.layers.iter().filter(|l| l.device.same_device(device));
        there
            .filter(|l| l.moe.experts.on_gpu())
            .map(|l| l.moe.experts.bytes())
            .sum()
    }

    /// What is to stay free on `device` beside what it holds there when another model comes to it: its steps' working
    /// area, a layer's experts where those in RAM are copied up for a prompt, and the plan's reserve (what is freed is
    /// the allocator's for a while yet).
    pub fn own_room(&self, device: &Device) -> u64 {
        let there = self.layers.iter().filter(|l| l.device.same_device(device));
        let copied = there.filter(|l| l.moe.copies_up()).map(|l| l.moe.experts.bytes()).max();
        self.work + copied.unwrap_or(0) + self.reserve
    }

    /// What it holds on each of its GPUs.
    pub fn gpus(&self) -> Vec<GpuUse> {
        let of = |(device, besides): &(Device, u64)| {
            let there = self.layers.iter().filter(|l| l.device.same_device(device));
            let experts = there.filter(|l| l.moe.experts.on_gpu()).map(|l| l.moe.experts.bytes());
            GpuUse {
                device: crate::device::device_name(device),
                bytes: besides + experts.sum::<u64>(),
                movable: self.movable(device),
                steps: self.own_room(device),
                back: self.back_room(device).map_or(0, |(_, room)| room),
            }
        };
        self.besides.iter().map(of).collect()
    }

    /// The layers whose experts are in RAM for want of room on their GPU: those its plan had none for, then those that
    /// went since ([`Self::make_room`]), in order. A placement that names its CPU layers keeps them there.
    pub fn aside(&self) -> &[usize] {
        &self.aside
    }

    /// Layer `il`'s experts read again from the body for `on`, the CPU or the layer's GPU, in place of those it has.
    fn place_experts(&mut self, il: usize, on: &Device) -> Result<()> {
        let (d, g) = (self.d, &mut self.body);
        let before = std::mem::take(&mut g.mapped_bytes);
        let p = |name: &str| format!("blk.{il}.{name}");
        let mut read = || -> Result<(Experts, Option<Linear>)> {
            let (gate, up, down, on_cpu) = (
                g.stacked(&p("ffn_gate_exps.weight"), on)?,
                g.stacked(&p("ffn_up_exps.weight"), on)?,
                g.stacked(&p("ffn_down_exps.weight"), on)?,
                on.is_cpu(),
            );
            let routes = [g.experts(il, [&gate, &up, &down], d)?, d];
            let router = match on_cpu {
                true => Some(Linear::dense(
                    g.dense_on(&p("ffn_gate_inp.weight"), &routes, &Device::Cpu)?,
                    None,
                )),
                false => None,
            };
            Ok((Experts::Stacked { gate, up, down, on_cpu }, router))
        };
        let read = read();
        let mapped = std::mem::replace(&mut g.mapped_bytes, before);
        let (experts, router) = read?;
        let moe = &mut self.layers[il].moe;
        let was = std::mem::replace(&mut moe.experts, experts);
        moe.router_host = router;
        if on.is_cpu() {
            self.body.mapped_bytes += mapped;
            self.aside.push(il);
            if self.decode_pool.is_none() {
                self.decode_pool = decode_pool(self.decode_threads)?;
            }
        } else {
            // the layer's pages of the map are no longer the model's
            let held = if self.body.map_weights { was.bytes() } else { 0 };
            self.body.mapped_bytes = self.body.mapped_bytes.saturating_sub(held);
            self.aside.retain(|&l| l != il);
            if !self.layers.iter().any(|l| l.moe.router_host.is_some()) {
                self.decode_pool = None;
            }
        }
        Ok(())
    }

    /// The bytes of its weights borrowed from the body's map (the experts in RAM, or every quantized tensor of a model
    /// on the CPU alone or on Metal): file pages, which the engine's admission counts held (its slot's `mapped`).
    pub fn mapped_bytes(&self) -> u64 {
        self.body.mapped_bytes
    }

    /// [`Self::forward`], showing `trace` the intermediate tensors under llama.cpp's names for them (`hc_mixed-0`,
    /// `l_last-0`, `result_norm`, ...), so a run can be compared with llama-eval-callback's dump.
    pub fn forward_traced(
        &self,
        tokens: &[u32],
        state: &mut Qwen4State,
        trace: &mut dyn FnMut(&str, &Tensor),
    ) -> Result<Vec<f32>> {
        self.forward_images_traced(tokens, &[], state, trace)
    }

    /// [`Self::forward_traced`] of tokens with `images` among them.
    pub fn forward_images_traced(
        &self,
        tokens: &[u32],
        images: &[ImageSpan],
        state: &mut Qwen4State,
        trace: &mut dyn FnMut(&str, &Tensor),
    ) -> Result<Vec<f32>> {
        let pass = self.run(tokens, images, state, trace, false)?;
        (|| pass.logits.squeeze(0)?.to_vec1::<f32>())().op(OP, &[("logits", &pass.logits)])
    }

    /// The residual after the last layer of each of `tokens` `(T, hc, d)` (what the MTP block reads) and the logits of
    /// the last `(1, vocab)` on the device. A prompt's piece, with its part of `images`; the caller splits a long
    /// prompt.
    pub fn forward_hidden(
        &self,
        tokens: &[u32],
        images: &[ImageSpan],
        state: &mut Qwen4State,
    ) -> Result<(Tensor, Tensor)> {
        let pass = self.on_pool(tokens.len(), || self.run(tokens, images, state, &mut |_, _| {}, false))?;
        Ok((pass.res, pass.logits))
    }

    /// A check of drafted tokens: each of `tokens`'s residual `(T, hc, d)` and logits `(T, vocab)`, the state left
    /// able to step back to after any of them ([`Self::rollback`]). The delta rule runs a token at a time.
    pub fn forward_checked(&self, tokens: &[u32], state: &mut Qwen4State) -> Result<(Tensor, Tensor)> {
        let pass = self.on_pool(tokens.len(), || self.run(tokens, &[], state, &mut |_, _| {}, true))?;
        Ok((pass.res, pass.logits))
    }

    /// The state stepped back to after the first `keep` (1 ..= T) tokens of the last [`Self::forward_checked`] call.
    pub fn rollback(&self, state: &mut Qwen4State, keep: usize) -> Result<()> {
        let cp = state
            .checkpoint
            .take()
            .ok_or_else(|| Error::op(OP, &[], "no checked call to step back from"))?;
        let t = cp.tokens.len();
        if keep == 0 || keep > t {
            return Err(Error::op(
                OP,
                &[],
                format!("keep {keep} of a checked call of {t} tokens"),
            ));
        }
        if keep == t {
            return Ok(());
        }
        if state.images.splits(cp.len + keep) {
            return Err(Error::op(OP, &[], format!("keep {keep} steps back into an image")));
        }
        state.len = cp.len + keep;
        state.images.truncate(state.len);
        state.history = cp.history;
        if let Some(engram) = &self.engram {
            state.history.rows(&engram.hash, &cp.tokens[..keep]);
        }
        for (il, layer) in self.layers.iter().enumerate() {
            if let (Some(ple), Some(rows)) = (&layer.ple, &cp.ple[il]) {
                state.ple[il] = Some(PleState::after(rows, keep, ple.history()?)?);
            }
            match (&cp.mixers[il], &mut state.mixers[il]) {
                (MixerTrail::Linear(trail), MixerState::Linear(s)) => *s = trail.state_after(keep)?,
                (MixerTrail::Full(len, rows), MixerState::Full(s)) => {
                    s.len = len + keep;
                    if let (Some(rows), Some(index), Mixer::Full(attn)) = (rows, s.index.as_mut(), &layer.mixer) {
                        let block = attn.indexer.as_ref().map_or(1, |ix| ix.block);
                        *index = index.after(rows, *len, keep, block)?;
                    }
                }
                _ => return Err(Error::op(OP, &[], format!("layer {il}'s trail is not its mixer's"))),
            }
        }
        Ok(())
    }

    /// The layers over `tokens`: the residual after the last `(T, hc, d)` on the main device, and the logits of every
    /// token recording a checkpoint (`check`) or of the last.
    fn run(
        &self,
        tokens: &[u32],
        images: &[ImageSpan],
        state: &mut Qwen4State,
        trace: &mut dyn FnMut(&str, &Tensor),
        check: bool,
    ) -> Result<Pass> {
        let mut seqs = [Seq {
            tokens,
            images,
            state,
            record: check,
            all: check,
        }];
        let mut passes = self.run_many(&mut seqs, trace)?;
        Ok(passes.remove(0))
    }

    /// Several sequences' tokens in one call (a batched step): their rows go through the layers together, the weights
    /// read once for all of them, and each sequence's through its own states (the PLE convolution's, the mixers').
    /// Each sequence's [`Seq::record`] and [`Seq::all`] as [`Self::forward_checked`] and [`Self::forward_hidden`] have
    /// them. Gives each its residual and logits.
    pub fn forward_many(&self, seqs: &mut [Seq<'_>]) -> Result<Vec<(Tensor, Tensor)>> {
        let total = seqs.iter().map(|s| s.tokens.len()).sum();
        let passes = self.on_pool(total, || self.run_many(seqs, &mut |_, _| {}))?;
        Ok(passes.into_iter().map(|p| (p.res, p.logits)).collect())
    }

    fn run_many(&self, seqs: &mut [Seq<'_>], trace: &mut dyn FnMut(&str, &Tensor)) -> Result<Vec<Pass>> {
        let n = seqs.len();
        if n == 0 || seqs.iter().any(|s| s.tokens.is_empty()) {
            return Err(Error::op(OP, &[], "a call with no tokens"));
        }
        let lens: Vec<usize> = seqs.iter().map(|s| s.tokens.len()).collect();
        let starts: Vec<usize> = lens
            .iter()
            .scan(0, |at, &len| {
                let start = *at;
                *at += len;
                Some(start)
            })
            .collect();
        let t: usize = lens.iter().sum();
        // Each sequence's rows of `x`, or the whole of it for one.
        let part = |x: &Tensor, i: usize| -> Result<Tensor> {
            if n == 1 {
                Ok(x.clone())
            } else {
                x.narrow(0, starts[i], lens[i]).op(OP, &[("x", x)])
            }
        };

        if seqs
            .iter()
            .any(|s| s.state.mixers.len() != self.layers.len() || s.state.ple.len() != self.layers.len())
        {
            return Err(Error::invalid(OP, "incomplete decoder state"));
        }
        let ids: Vec<u64> = seqs.iter().flat_map(|s| s.tokens.iter().map(|&t| t as u64)).collect();
        let first = self.layers.first().map_or(&self.device, |l| &l.device);
        let emb = self.embed.gather(&ids, first)?;
        for (i, s) in seqs.iter_mut().enumerate() {
            s.state.images.enter(s.images, s.state.len, lens[i])?;
            write_embeds(&emb, starts[i], s.state.len, lens[i], s.images)?;
        }
        let res = self.initial(&emb, t)?;
        let mut batch = Vec::with_capacity(n);
        let mut rows = Vec::new();
        for (i, s) in seqs.iter_mut().enumerate() {
            let check = s.record.then(|| Checkpoint {
                len: s.state.len,
                tokens: s.tokens.to_vec(),
                history: s.state.history.clone(),
                ple: vec![None; self.layers.len()],
                mixers: Vec::with_capacity(self.layers.len()),
            });
            if let Some(engram) = &self.engram {
                rows.extend(s.state.history.rows(&engram.hash, s.tokens));
            }
            batch.push(Segment {
                start: starts[i],
                len: lens[i],
                turns: Turns::new(&self.rope, &s.state.images),
                mixers: &mut s.state.mixers,
                ple: &mut s.state.ple,
                check,
            });
        }
        trace("hc_init", &res);
        // The engram's rows are read on its reader threads while the layers before the PLE layer run (a row the page
        // cache does not hold is a disk read), and collected when that layer needs them.
        let res = match &self.engram {
            Some(Engram { table, .. }) => {
                let (sent, received) = std::sync::mpsc::channel();
                table.readers()?.in_place_scope(|scope| {
                    scope.spawn(move |_| {
                        let _ = sent.send(self.prepare_engram(table, &rows, n, t, first));
                    });
                    self.run_layers(
                        &mut batch,
                        0,
                        res,
                        || {
                            received
                                .recv()
                                .map_err(|_| Error::invalid(OP, "the engram's reader stopped"))?
                        },
                        trace,
                    )
                })?
            }
            None => self.run_layers(&mut batch, 0, res, || Err(no_engram()), trace)?,
        };
        let checkpoints: Vec<_> = batch.into_iter().map(|s| s.check).collect();
        for ((s, check), len) in seqs.iter_mut().zip(checkpoints).zip(&lens) {
            if check.is_some() {
                s.state.checkpoint = check;
            }
            s.state.len += len;
        }
        let res = res.to_device(&self.device).op(OP, &[("res", &res)])?;
        // The rows whose logits each sequence wants, the head over all of them at once.
        let mut wanted = Vec::with_capacity(n);
        for (i, s) in seqs.iter().enumerate() {
            wanted.push(if s.all {
                part(&res, i)?
            } else {
                res.narrow(0, starts[i] + lens[i] - 1, 1).op(OP, &[("res", &res)])?
            });
        }
        let counts: Vec<usize> = seqs.iter().map(|s| if s.all { s.tokens.len() } else { 1 }).collect();
        let mixed = self.head_hc.mix(&join(wanted)?)?.mixed;
        trace("result_norm", &mixed);
        let logits = self.output.forward(&mixed)?;
        trace("result_output", &logits);
        let mut passes = Vec::with_capacity(n);
        let mut at = 0;
        for (i, &count) in counts.iter().enumerate() {
            let logits = if n == 1 {
                logits.clone()
            } else {
                logits.narrow(0, at, count).op(OP, &[("logits", &logits)])?
            };
            at += count;
            passes.push(Pass {
                res: part(&res, i)?,
                logits,
            });
        }
        Ok(passes)
    }

    // On a one-layer Vulkan split the primary can finish both engram projections during layer zero.
    // Keep batched calls on their original per-sequence projection shapes.
    fn prepare_engram(
        &self,
        table: &EngramTable,
        rows: &[u64],
        sequences: usize,
        tokens: usize,
        first: &Device,
    ) -> Result<(Tensor, Option<Projected>)> {
        if sequences == 1 && tokens >= 32 && first.is_vulkan() {
            let next = self.layers.iter().find_map(|l| l.ple.as_ref().map(|p| (&l.device, p)));
            if let Some((device, ple)) = next.filter(|(device, _)| device.is_vulkan() && !first.same_device(device)) {
                let rows = table.gather(rows, device)?;
                let emb = rows.reshape((tokens, ())).op(OP, &[("engram", &rows)])?;
                let projected = ple.project(&emb)?;
                // Submit this small batch now, before the residual arrives on this queue.
                device.synchronize().op(OP, &[("engram", &emb)])?;
                return Ok((emb, Some(projected)));
            }
        }
        Ok((table.gather(rows, &Device::Cpu)?, None))
    }

    fn initial(&self, emb: &Tensor, t: usize) -> Result<Tensor> {
        (|| emb.unsqueeze(1)?.broadcast_as((t, self.hc, self.d))?.contiguous())().op(OP, &[("embed", emb)])
    }

    // Both devices run this same layer loop. A stage receives just its own state slices.
    fn run_layers(
        &self,
        batch: &mut [Segment<'_>],
        offset: usize,
        mut res: Tensor,
        mut gather: impl FnMut() -> Result<(Tensor, Option<Projected>)>,
        trace: &mut dyn FnMut(&str, &Tensor),
    ) -> Result<Tensor> {
        let n = batch.len();
        let t = res.dim(0).op(OP, &[("res", &res)])?;
        let mut ngram: Option<Tensor> = None;

        for (local, layer) in self.layers[offset..offset + batch[0].mixers.len()].iter().enumerate() {
            let il = offset + local;
            if !res.device().same_device(&layer.device) {
                // The split's boundary: the residual crosses to this layer's GPU, in f16. The copy goes through the
                // host (two GeForce cards have no peer access), 16 MB for a 512-token chunk in f32, mostly over the
                // second card's x4 link; its values stay small (|x| at most 19 at Qwen4's boundary, where f16 has
                // 65,504 and a relative step of 2^-11).
                res = (|| res.to_dtype(DType::F16)?.to_device(&layer.device)?.to_dtype(DType::F32))()
                    .op(OP, &[("res", &res)])?;
            }
            if let Some(ple) = &layer.ple {
                let mut projected = None;
                let embedded = match &ngram {
                    Some(n) if n.device().same_device(&layer.device) => n.clone(),
                    Some(n) => {
                        let n = n.to_device(&layer.device).op(OP, &[("engram", n)])?;
                        ngram = Some(n.clone());
                        n
                    }
                    None => {
                        let (rows, ready) = gather()?;
                        projected = ready;
                        let n = (|| rows.to_device(&layer.device)?.reshape((t, ())))().op(OP, &[("engram", &rows)])?;
                        trace("ple_embd", &n);
                        ngram = Some(n.clone());
                        n
                    }
                };
                let mut outs = Vec::with_capacity(n);
                for s in batch.iter_mut() {
                    let (x, e) = (s.part(&res)?, s.part(&embedded)?);
                    let ple_state = s.ple[local]
                        .as_mut()
                        .ok_or_else(|| Error::op(OP, &[], format!("layer {il}'s PLE has no state")))?;
                    let input = match projected.take() {
                        Some(ready) => ready,
                        None => ple.project(&e)?,
                    };
                    let (out, rows) = ple.forward_projected(&x, input, ple_state, s.check.is_some())?;
                    if let Some(check) = &mut s.check {
                        check.ple[il] = rows;
                    }
                    outs.push(out);
                }
                res = join(outs)?;
                trace(&format!("ple_out-{il}"), &res);
            }
            let mix = layer.mixer_hc.mix(&res)?;
            trace(&format!("hc_mixed-{il}"), &mix.mixed);
            let mut outs = Vec::with_capacity(n);
            let mut name = "";
            for s in batch.iter_mut() {
                let x = s.part(&mix.mixed)?;
                let out = match (&layer.mixer, &mut s.mixers[local], &mut s.check) {
                    (Mixer::Linear(net), MixerState::Linear(st), Some(check)) => {
                        let (out, trail) = net.forward_recorded(&x, st)?;
                        check.mixers.push(MixerTrail::Linear(trail));
                        out
                    }
                    (Mixer::Linear(net), MixerState::Linear(st), None) => net.forward(&x, st)?,
                    (Mixer::Full(attn), MixerState::Full(st), checkpoint) => {
                        let len = st.len;
                        let (out, rows) = attn.forward_recorded(&x, st, &s.turns)?;
                        if let Some(check) = checkpoint {
                            check.mixers.push(MixerTrail::Full(len, rows));
                        }
                        out
                    }
                    _ => return Err(Error::op(OP, &[], format!("layer {il}'s state is not its mixer's"))),
                };
                name = match layer.mixer {
                    Mixer::Linear(_) => "linear_attn_out",
                    Mixer::Full(_) => "attn_output",
                };
                outs.push(out);
            }
            let out = join(outs)?;
            trace(&format!("{name}-{il}"), &out);
            res = layer.mixer_hc.add(&res, &out, &mix)?;
            let mix = layer.ffn_hc.mix(&res)?;
            let out = layer.moe.forward(&mix.mixed)?;
            trace(&format!("ffn_out-{il}"), &out);
            res = layer.ffn_hc.add(&res, &out, &mix)?;
            trace(&format!("l_last-{il}"), &res);
        }

        Ok(res)
    }
}

struct Segment<'a> {
    start: usize,
    len: usize,
    turns: Turns<'a>,
    mixers: &'a mut [MixerState],
    ple: &'a mut [Option<PleState>],
    check: Option<Checkpoint>,
}

impl Segment<'_> {
    fn part(&self, x: &Tensor) -> Result<Tensor> {
        if self.start == 0 && x.dims().first() == Some(&self.len) {
            Ok(x.clone())
        } else {
            x.narrow(0, self.start, self.len).op(OP, &[("x", x)])
        }
    }
}

#[path = "pipeline.rs"]
mod pipeline;

/// One sequence of a batched call ([`Qwen4::forward_many`]).
pub struct Seq<'a> {
    pub tokens: &'a [u32],
    /// The images among the tokens, by their places in the sequence; one may begin before them or end after.
    pub images: &'a [ImageSpan],
    pub state: &'a mut Qwen4State,
    /// Leave the state able to step back to after any of the tokens ([`Qwen4::rollback`]), as a check of drafts does.
    pub record: bool,
    /// The logits of every token, else of the last.
    pub all: bool,
}

/// What [`Qwen4::run`] gives: the residual after the last layer `(T, hc, d)` and the logits `(rows, vocab)`.
struct Pass {
    res: Tensor,
    logits: Tensor,
}

fn join(parts: Vec<Tensor>) -> Result<Tensor> {
    if parts.len() == 1 {
        Ok(parts.into_iter().next().expect("one"))
    } else {
        Tensor::cat(&parts, 0).op(OP, &[])
    }
}

/// A layer with a per-layer embedding in a model with no table for it, which no loaded one is.
fn no_engram() -> Error {
    Error::invalid(OP, "the model has no engram")
}

/// Whether a GPU's tensors live in the system's memory, so that experts left to the CPU would take the same RAM: Metal's,
/// and an integrated GPU on Vulkan whose heap is the system's RAM (nearly all of it, not a carve-out set aside for the
/// GPU, as an AMD APU's BIOS can make one: this box's 9900X has a heap of 16 GB of its 60).
fn shares_system_memory(device: &Device) -> bool {
    if device.is_metal() {
        return true;
    }
    if !crate::device::is_integrated_gpu(device) {
        return false;
    }
    #[cfg(feature = "vulkan")]
    if let Some(candle_core::Device::Vulkan(vulkan)) = device.as_candle() {
        let total = crate::hardware::memory().total_bytes;
        return total.is_some_and(|total| vulkan.info().memory >= total / 10 * 9);
    }
    false
}

#[cfg(test)]
mod tests {
    use super::{room_to_return, SETTLED};

    /// Two layers that fit together go back though a prompt's copy would not fit beside one of them; more than fit go
    /// while a copy does; and with layers the plan left in RAM the copy stays needed.
    #[test]
    fn layers_go_back_when_they_all_fit_or_a_copy_does() {
        let (layer, copied, work) = (100, 250, 20);
        assert_eq!(room_to_return(&[], copied, work), 0);
        assert_eq!(room_to_return(&[(layer, false); 1], copied, work), 120);
        assert_eq!(room_to_return(&[(layer, false); 2], copied, work), 220, "both");
        assert_eq!(
            room_to_return(&[(layer, false); 9], copied, work),
            370,
            "one and a copy"
        );
        assert_eq!(room_to_return(&[(layer, true), (layer, false)], copied, work), 370);
        assert_eq!(room_to_return(&[(layer, true); 2], copied, work), 370 + SETTLED);
    }
}
