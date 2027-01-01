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

//! Where a Qwen4 load puts its weights (plans/archive/Qwen4-Local.md §5): a [`PlacementConfig`] (the device, its memory budget,
//! the context and prompt chunk to leave room for, overrides) and the model's sizes read from its GGUF's header
//! ([`ModelSizes`]) give a [`Plan`]: the dense weights, the state and a working area on the device, then as many
//! layers' routed experts as fit, from the last layer down; the rest stay on the CPU. With a second GPU the first
//! layers go there whole instead ([`Plan::split`]). With no `contexts` set, the plan chooses how many conversations it
//! holds on the device from what the weights leave free ([`MAX_AUTO_CONTEXTS`] at most), less a reserve on each GPU for
//! the other models ([`PlacementConfig::reserve_others`]).
//!
//! A GPU that shares the system's RAM (a Mac's Metal, an integrated GPU on Vulkan) holds the whole model or the load is
//! refused ([`Plan::shared`]).
//!
//! **The vision tower** ([`VisionSizes`], where the model has one) is placed after, in what the decoder leaves
//! ([`VisionPlace`]): it never moves a layer or takes a context, so a model that can see answers text as fast as one
//! that cannot. Where no GPU has room to keep it, it waits in RAM and is copied to the GPU for an image.
//!
//! The working area per prompt token and the fixed reserve are calibrated on the reference box (an RTX 5070 Ti of 16
//! GB), and hold on an M1 Pro of 32 GB (plans/archive/Qwen4-Metal.md); an 8 GB GPU is the other configuration it is meant for.

use std::path::Path;

use candle_core::quantized::gguf_file::Content;
use candle_core::quantized::GgmlDType;

use super::arch::Arch;
use crate::error::{Error, Result};
use crate::tensor::DType;

const GIB: u64 = 1 << 30;

/// Bytes a prompt chunk's activations take on the device per token (the residual's four streams and their mixes, the
/// projections' outputs, the experts' per-choice rows, attention's scores), calibrated on the reference box.
pub const WORK_PER_TOKEN: u64 = 384 << 10;

/// Device memory the run takes beyond the weights, the cache and the working area: the kernels' modules and the
/// libraries' workspaces, loaded at first use (0.20-0.23 GiB measured on the reference box after a prompt).
pub const RUNTIME: u64 = GIB / 4;

/// What CUDA's memory pool holds past the tensors in use on each GPU with more than one context, beyond what
/// [`PlacementConfig::reserve`] covers: the calls' states, kept among the large tensors of others' prompts, leave parts of
/// its blocks free that no other tensor fits. On the reference box (2027-01-01) the pool held up to 285 MiB more than was in
/// use with one context, and 500 to 830 with two to four; a step of three ran out of memory with the reserve alone.
pub const POOL_SLACK: u64 = GIB / 2;

/// How far past the RAM the system counts as available a load on a GPU that shares it may go: idle programs' pages are
/// compressed for that much with next to no swapping (on an M1 Pro of 32 GB, about 2 GB over swapped 90 MB).
pub const SHARED_SLACK: u64 = GIB * 3 / 2;

/// The attention cache's element type (the `kv_cache` setting): `auto` is f16 on a GPU and f32 on the CPU, whose
/// attention reads f32 alone; `fp8` (e4m3, a GPU's) holds a value in a byte, with a sixteenth of its size as its step
/// (Qwen4's keys and values stay well within its range, 448).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum KvCache {
    #[default]
    Auto,
    F32,
    F16,
    Fp8,
}

impl KvCache {
    /// `auto`, `f32`, `f16` or `fp8`.
    pub fn parse(name: &str) -> Result<Self> {
        match name {
            "auto" => Ok(KvCache::Auto),
            "f32" => Ok(KvCache::F32),
            "f16" => Ok(KvCache::F16),
            "fp8" => Ok(KvCache::Fp8),
            other => Err(Error::Invalid {
                op: "qwen4.placement".to_string(),
                message: format!("kv_cache {other:?}: auto, f32, f16 or fp8"),
            }),
        }
    }

    /// The element type on a device, a GPU's (`gpu`) or the CPU's; f16 or fp8 on the CPU is an error.
    pub fn dtype(self, gpu: bool) -> Result<crate::tensor::DType> {
        use crate::tensor::DType;
        match (self, gpu) {
            (KvCache::Auto, true) | (KvCache::F16, true) => Ok(DType::F16),
            (KvCache::Fp8, true) => Ok(DType::F8E4M3),
            (KvCache::Auto, false) | (KvCache::F32, _) => Ok(DType::F32),
            (KvCache::F16, false) | (KvCache::Fp8, false) => Err(Error::Invalid {
                op: "qwen4.placement".to_string(),
                message: format!("kv_cache {self:?}: the CPU's attention reads an f32 cache"),
            }),
        }
    }

    /// Bytes a value on a GPU.
    pub fn bytes(self) -> u64 {
        match self {
            KvCache::F32 => 4,
            KvCache::Auto | KvCache::F16 => 2,
            KvCache::Fp8 => 1,
        }
    }
}

/// How a load is placed. Every field has a default meant for one GPU of 16 GB.
#[derive(Debug, Clone, PartialEq)]
pub struct PlacementConfig {
    /// `cpu`, `cuda:N`, `vulkan:N` or `metal` (`moqui_ml`'s device names); `auto` the best this binary has.
    pub device: String,
    /// Device memory the model may use; `None` for what the device has free less [`Self::reserve`].
    pub device_memory: Option<u64>,
    /// Device memory left alone: the driver's own use, its allocator's slack, other models.
    pub reserve: u64,
    /// Memory on each GPU the plan uses that contexts it chooses by itself leave for the other models (the speech
    /// models and the embedder): the first context is not held to it, nor contexts the config sets
    /// ([`RESERVE_OTHERS`]).
    pub reserve_others: u64,
    /// Tokens the attention cache is sized for.
    pub context: usize,
    /// The contexts on the device at once, each with its caches for [`Self::context`] (others are parked in RAM);
    /// `None` for as many as the memory the weights leave holds, from 1 to [`MAX_AUTO_CONTEXTS`] ([`Plan::new`]).
    pub contexts: Option<usize>,
    /// The fewest contexts a plan that chooses them holds where they fit at all, for them too moving weights off the device:
    /// a model that lends one for minutes (a live conversation) has another for its chats.
    pub contexts_least: usize,
    /// The longest piece a prompt is run in; it bounds the working area.
    pub prefill_chunk: usize,
    /// The layers, from the first, whose experts stay on the CPU; `None` to fit as many on the device as the budget
    /// allows.
    pub cpu_expert_layers: Option<usize>,
    /// Bytes of RAM for the engram's row cache; 0 for none.
    pub engram_cache: u64,
    /// The threads a decode step's CPU work (the experts held there beside a GPU, or the whole step on a CPU alone)
    /// runs on; `None` for a quarter of the logical CPUs ([`super::model::default_decode_threads`]), 0 for all.
    pub cpu_decode_threads: Option<usize>,
    /// A second GPU (`cuda:N`, or `vulkan:N` beside a Vulkan one) that holds the first layers whole (their weights, experts and state), as many as the
    /// device has no room for; `None` to hold those layers' experts on the CPU.
    pub second_device: Option<String>,
    /// An automatically chosen Vulkan peer may be busy. Keep the single-card plan available in that case.
    pub auto_vulkan_second: bool,
    /// Whether to load the multi-token prediction block, to draft tokens: on the device, with its cache for the
    /// context ([`ModelSizes::mtp`]).
    pub mtp: bool,
    /// The most tokens the block drafts a step, whose check keeps a state for each ([`step_states`]).
    pub drafts: usize,
    /// The attention cache's element type ([`KvCache`]).
    pub kv_cache: KvCache,
    /// The vision tower to place too; `None` for a model that sees no images.
    pub vision: Option<VisionSizes>,
    /// By GPU (its name), the bytes of its free memory other models will take, or free (negative): the plan has the rest.
    pub others: Vec<(String, i64)>,
}

impl Default for PlacementConfig {
    fn default() -> Self {
        PlacementConfig {
            device: "auto".to_string(),
            device_memory: None,
            reserve: GIB / 2,
            reserve_others: RESERVE_OTHERS,
            context: 8192,
            contexts: Some(1),
            contexts_least: 1,
            prefill_chunk: 512,
            cpu_expert_layers: None,
            engram_cache: 0,
            cpu_decode_threads: None,
            second_device: None,
            auto_vulkan_second: false,
            mtp: false,
            drafts: 3,
            kv_cache: KvCache::Auto,
            vision: None,
            others: Vec::new(),
        }
    }
}

/// What the vision tower needs, from its GGUF's header.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct VisionSizes {
    /// Its weights on a GPU, at f16.
    pub weights: u64,
}

/// What encoding an image of `tokens` takes on a GPU beside the tower's weights at f16 ([`super::vision::Tower::room`]);
/// on Vulkan, which frees what is dropped later, 1.5 GiB at the least.
pub fn image_work(tokens: usize, vulkan: bool) -> u64 {
    let room = super::vision::tower::room(tokens, DType::F16);
    if vulkan {
        room.max(GIB * 3 / 2)
    } else {
        room
    }
}

/// GPU memory left free beside an image being encoded there.
const VISION_MARGIN: u64 = 128 << 20;

impl VisionSizes {
    /// The sizes of the tower in the GGUF `mmproj`.
    pub fn read(mmproj: &Path) -> Result<Self> {
        let mut file = std::fs::File::open(mmproj).map_err(|e| Error::io(mmproj, e))?;
        let content = Content::read(&mut file).map_err(|e| Error::format(mmproj, e))?;
        let values = content.tensor_infos.values().try_fold(0u64, |sum, t| {
            sum.checked_add(t.shape.elem_count_checked().ok()? as u64)
        });
        match values.and_then(|n| n.checked_mul(2)) {
            Some(weights) => Ok(VisionSizes { weights }),
            None => Err(Error::format(mmproj, "its tensors' sizes overflow")),
        }
    }

    /// The room it needs on a GPU with the largest image the limits give.
    pub fn room(&self, vulkan: bool) -> u64 {
        let most = super::vision::ImageLimits::default().max_tokens;
        self.weights + image_work(most, vulkan)
    }
}

/// Where the vision tower is.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum VisionPlace {
    /// Kept on this GPU, in what the decoder leaves free there.
    Kept(String),
    /// In RAM, and copied to this GPU for an image. Where its free memory is not enough then, the experts of as many
    /// layers as that takes move to RAM at the image, until there is room again: `moves` as the plan sees it.
    Copied { device: String, moves: usize },
    /// On the CPU, where no GPU can take it.
    Cpu,
}

impl VisionPlace {
    /// As the plan says it.
    pub fn text(&self, sizes: VisionSizes) -> String {
        let gib = sizes.weights as f64 / GIB as f64;
        match self {
            VisionPlace::Kept(device) => format!("the vision tower on {device} ({gib:.1} GiB)"),
            VisionPlace::Copied { device, moves } => {
                let first = match moves {
                    0 => String::new(),
                    1 => ", the first of which moves the experts of a layer to RAM".to_string(),
                    n => format!(", the first of which moves the experts of {n} layers to RAM"),
                };
                format!("the vision tower in RAM ({gib:.1} GiB), copied to {device} for an image{first}")
            }
            VisionPlace::Cpu => "the vision tower on the CPU (a large image takes about half a minute)".to_string(),
        }
    }
}

/// What the model needs, from its GGUF's header.
#[derive(Debug, Clone, PartialEq)]
pub struct ModelSizes {
    /// The weights that go to the device whatever the experts' placement: projections, norms, routers, the output
    /// head (a half precision tensor counts at f32, as it loads dequantized).
    pub dense: u64,
    /// Each layer's three expert tensors, as stored.
    pub experts: Vec<u64>,
    /// The attention cache per token, at f32 (keys and values of the full attention layers; [`cache_bytes`] gives it
    /// at the cache's type).
    pub kv_per_token: u64,
    /// The recurrent and convolution states of one sequence.
    pub state: u64,
    /// By layer: its weights other than the experts (included in `dense`), its attention cache per token and its
    /// recurrent state (included in `kv_per_token` and `state`).
    pub layer_dense: Vec<u64>,
    pub layer_kv_per_token: Vec<u64>,
    pub layer_state: Vec<u64>,
    /// By layer, QSA's block keys per token (f32, a key of `indexer.key_length` a block; 0 for a layer without
    /// an indexer). Counted with the layer's cache wherever it is.
    pub layer_index_per_token: Vec<u64>,
    /// The MTP block's weights (its layer and the parts around it; not its indexer) and its cache per token.
    pub mtp: u64,
    pub mtp_kv_per_token: u64,
    /// Per layer, whether its experts, held on the CPU, run a prompt's tokens there rather than being copied up to the
    /// device: where our candle fork has the CPU kernel for their dtypes (and on a device with no grouped expert GEMM,
    /// always). Those layers need no room on the device to be copied into.
    pub cpu_prompts: Vec<bool>,
}

impl ModelSizes {
    /// The sizes of the body `body` (the GGUF's first shard).
    pub fn read(body: &Path) -> Result<Self> {
        let mut file = std::fs::File::open(body).map_err(|source| Error::Io {
            path: body.to_path_buf(),
            source,
        })?;
        let content = Content::read(&mut file).map_err(|e| Error::format(body, e))?;
        let arch = Arch::of(&content).map_err(|e| Error::format(body, e))?;
        let meta = |k: &str| -> Result<u64> {
            let key = arch.key(k);
            content
                .metadata
                .get(&key)
                .and_then(|v| v.to_u32().ok())
                .map(u64::from)
                .ok_or_else(|| Error::format(body, format!("no {key}")))
        };
        // The header's counts are a downloaded file's: a layer count past the tensors it has, or a product of its sizes
        // that overflows, is a broken file, refused rather than wrapped.
        let too_big = |what: &str| Error::format(body, format!("{what} overflows"));
        let layers = meta("block_count")?
            .checked_sub(meta("nextn_predict_layers").unwrap_or(0))
            .ok_or_else(|| Error::format(body, "more next-token layers than blocks"))?;
        if layers > content.tensor_infos.len() as u64 {
            return Err(Error::format(
                body,
                format!("{layers} blocks but {} tensors", content.tensor_infos.len()),
            ));
        }
        let layers = layers as usize;
        let product = |what: &str, factors: &[u64]| -> Result<u64> {
            factors
                .iter()
                .try_fold(1u64, |a, &b| a.checked_mul(b))
                .ok_or_else(|| too_big(what))
        };
        let mut sizes = ModelSizes {
            dense: 0,
            experts: vec![0; layers],
            kv_per_token: 0,
            state: 0,
            layer_dense: vec![0; layers],
            layer_kv_per_token: vec![0; layers],
            layer_state: vec![0; layers],
            layer_index_per_token: vec![0; layers],
            mtp: 0,
            mtp_kv_per_token: 0,
            cpu_prompts: vec![false; layers],
        };
        let mut dtypes: Vec<[Option<GgmlDType>; 3]> = vec![[None; 3]; layers];
        for (name, info) in &content.tensor_infos {
            // Checked arithmetic throughout, as the dims are the file's: an overflow is a format error, not a wrapped
            // size. (candle's reader already refuses a tensor whose size overflows or that is past the file's end,
            // upstream #3583, but the sums over all the tensors are this code's own.)
            let overflows = || Error::format(body, format!("{name}: a size of shape {:?} overflows", info.shape));
            let counted = info.shape.elem_count_checked().ok().and_then(|elems| {
                let stored = (elems / info.ggml_dtype.block_size()).checked_mul(info.ggml_dtype.type_size())?;
                let as_f32 = elems.checked_mul(4)?;
                Some((stored as u64, as_f32 as u64))
            });
            let Some((stored, as_f32)) = counted else {
                return Err(overflows());
            };
            let add = |sum: &mut u64, n: u64| -> Result<()> {
                *sum = sum.checked_add(n).ok_or_else(overflows)?;
                Ok(())
            };
            let layer: Option<usize> = name
                .strip_prefix("blk.")
                .and_then(|r| r.split('.').next())
                .and_then(|n| n.parse().ok());
            // The MTP block (counted apart) and the token table (read a row at a time on the host) are not on the
            // device with the layers; QSA's indexers are, in the layers' weights.
            if layer.is_some_and(|l| l >= layers) && !name.contains(".indexer.") {
                let dequantized = matches!(info.ggml_dtype, GgmlDType::F32 | GgmlDType::F16 | GgmlDType::BF16);
                let size = if dequantized && !name.contains("_exps.") {
                    as_f32
                } else {
                    stored
                };
                add(&mut sizes.mtp, size)?;
            }
            if layer.is_some_and(|l| l >= layers) || name == "token_embd.weight" {
                continue;
            }
            match (layer, name.contains("_exps.")) {
                (Some(l), true) => {
                    add(&mut sizes.experts[l], stored)?;
                    let which = ["ffn_gate_exps", "ffn_up_exps", "ffn_down_exps"]
                        .iter()
                        .position(|w| name.contains(w));
                    if let Some(w) = which {
                        dtypes[l][w] = Some(info.ggml_dtype);
                    }
                }
                _ => {
                    let dequantized = matches!(info.ggml_dtype, GgmlDType::F32 | GgmlDType::F16 | GgmlDType::BF16);
                    let size = if dequantized { as_f32 } else { stored };
                    add(&mut sizes.dense, size)?;
                    if let Some(l) = layer {
                        add(&mut sizes.layer_dense[l], size)?;
                    }
                }
            }
        }
        for (cpu, d) in sizes.cpu_prompts.iter_mut().zip(&dtypes) {
            if let [Some(g), Some(u), Some(dn)] = *d {
                *cpu = candle_core::quantized::QTensor::moe_swiglu_cpu_prompt_kernel(g, u, dn);
            }
        }
        // Which layers are recurrent: the header's list, else every one but each `full_attention_interval`th.
        let interval = meta("full_attention_interval").unwrap_or(4) as usize;
        let recurrent = arch.recurrent(&content, layers, interval);
        let (kv_heads, head) = (meta("attention.head_count_kv")?, meta("attention.key_length")?);
        let (v_heads, state) = (meta("ssm.time_step_rank")?, meta("ssm.state_size")?);
        let channels = product("ssm.group_count", &[2, meta("ssm.group_count")?, state])?
            .checked_add(product("ssm.time_step_rank", &[v_heads, state])?)
            .ok_or_else(|| too_big("the recurrent channels"))?;
        let index_dim = meta("attention.indexer.key_length").unwrap_or(0);
        let compress: Vec<u64> = content
            .metadata
            .get(&arch.key("attention.compress_ratios"))
            .and_then(|v| v.to_vec().ok())
            .map(|v| v.iter().map(|r| r.to_i32().map_or(0, |r| r.max(0) as u64)).collect())
            .unwrap_or_default();
        let layer_state = product("the recurrent state", &[v_heads, state, state])?
            .checked_add(product("the recurrent channels", &[3, channels])?)
            .and_then(|n| n.checked_mul(4))
            .ok_or_else(|| too_big("the recurrent state"))?;
        let kv_per_token = product("the attention cache", &[2, kv_heads, head, 4])?;
        let index_per_token = product("the indexer's keys", &[index_dim, 4])?;
        for l in 0..layers {
            if recurrent[l] {
                sizes.layer_state[l] = layer_state;
            } else {
                sizes.layer_kv_per_token[l] = kv_per_token;
                if let Some(&block) = compress.get(l).filter(|&&b| b > 0) {
                    sizes.layer_index_per_token[l] = index_per_token / block;
                }
            }
        }
        sizes.kv_per_token = sizes
            .layer_kv_per_token
            .iter()
            .try_fold(0u64, |a, &b| a.checked_add(b))
            .ok_or_else(|| too_big("the attention cache"))?;
        if arch == Arch::Qwen35Moe {
            // its drafting block is not loaded
            sizes.mtp = 0;
        } else if meta("nextn_predict_layers").unwrap_or(0) > 0 {
            sizes.mtp_kv_per_token = kv_per_token;
        }
        sizes.state = sizes
            .layer_state
            .iter()
            .try_fold(0u64, |a, &b| a.checked_add(b))
            .ok_or_else(|| too_big("the recurrent state"))?;
        Ok(sizes)
    }
}

/// A placement and the numbers it came from, to print and to tune.
#[derive(Debug, Clone, PartialEq)]
pub struct Plan {
    /// The model's layers.
    pub layers: usize,
    /// The layers, from the first, whose experts stay on the CPU.
    pub cpu_expert_layers: usize,
    /// The budget on the device.
    pub budget: u64,
    /// Dense weights, the attention cache for the context, the state, the working area and the run's own
    /// ([`RUNTIME`]).
    pub fixed: u64,
    /// The experts on the device.
    pub device_experts: u64,
    /// The experts on the CPU (in RAM).
    pub host_experts: u64,
    /// Room for one CPU layer's experts copied up for a prompt (0 when none stay on the CPU, or all that may run
    /// prompts there).
    pub prompt_copy: u64,
    /// The layers, from the first, held whole on [`PlacementConfig::second_device`] (0 without one).
    pub second_layers: usize,
    /// What they take there: their weights, cache and state, a working area and the run's own.
    pub second_used: u64,
    /// The second GPU's budget (0 without one).
    pub second_budget: u64,
    /// The contexts it holds on the devices, each with its caches for the context.
    pub contexts: usize,
    /// Whether the plan chose [`Self::contexts`] (the config set none).
    pub contexts_chosen: bool,
    /// The attention caches of every context on the devices (with QSA's block keys and the MTP block's cache).
    pub cache: u64,
    /// What its chosen contexts, more than one, left for the other models on each GPU it uses (0 when it chose one, or
    /// the config set its contexts).
    pub reserve_others: u64,
    /// Why it chose no more contexts than it did ([`ContextsLimit`]; `None` when the config set them, or at the most).
    pub contexts_limit: Option<ContextsLimit>,
    /// Where the vision tower goes, with its sizes ([`Self::with_vision`]).
    pub vision: Option<(VisionPlace, VisionSizes)>,
}

/// Why a plan choosing its contexts took no more.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ContextsLimit {
    /// One more would move experts off the device.
    ExpertsOff,
    /// One more would move a layer to the second GPU.
    LayerToSecond,
    /// One more would leave less than [`PlacementConfig::reserve_others`] free on a GPU it uses.
    Reserve(u64),
    /// One more does not fit at all.
    NoRoom,
}

impl ContextsLimit {
    /// As the plan says it: `a second would move a layer to the second GPU`.
    pub fn text(self, next: usize) -> String {
        let more = match next {
            2 => "a second".to_string(),
            3 => "a third".to_string(),
            n => format!("a {n}th"),
        };
        match self {
            ContextsLimit::ExpertsOff => format!("{more} would move experts off the GPU"),
            ContextsLimit::LayerToSecond => format!("{more} would move a layer to the second GPU"),
            ContextsLimit::Reserve(kept) => format!(
                "{more} would leave less than the {:.1} GiB kept for other models on a GPU",
                kept as f64 / GIB as f64
            ),
            ContextsLimit::NoRoom => format!("{more} does not fit"),
        }
    }
}

impl PlacementConfig {
    /// The settings as asked, but no larger than a plan can add up in 64 bits: far past what any machine holds, so such a
    /// plan does not fit, where a sum that wrapped could seem to.
    pub(crate) fn bounded(mut self) -> Self {
        const TOKENS: usize = 1 << 30;
        const CONTEXTS: usize = 1 << 10;
        const BYTES: u64 = 1 << 50;
        self.context = self.context.min(TOKENS);
        self.prefill_chunk = self.prefill_chunk.min(TOKENS);
        self.contexts = self.contexts.map(|n| n.min(CONTEXTS));
        self.drafts = self.drafts.min(super::context::MAX_DRAFTS);
        self.engram_cache = self.engram_cache.min(BYTES);
        self.reserve = self.reserve.min(BYTES);
        self.reserve_others = self.reserve_others.min(BYTES);
        self
    }

    /// What the other models ([`Self::others`]) leave of `free` bytes on the GPU `name`.
    pub fn left_of(&self, name: &str, free: u64) -> u64 {
        let on = |(gpu, _): &&(String, i64)| gpu == name;
        let taken = self
            .others
            .iter()
            .filter(on)
            .fold(0i64, |sum, (_, n)| sum.saturating_add(*n));
        free.saturating_add_signed(taken.saturating_neg())
    }
}

/// A cache's bytes at f32 (`ModelSizes`' `kv_per_token`) at the config's cache type.
pub fn cache_bytes(config: &PlacementConfig, at_f32: u64) -> u64 {
    at_f32 / 4 * config.kv_cache.bytes()
}

/// The memory on each GPU a plan's chosen contexts leave for the other models, by default (`reserve_others_mb`): the
/// framework's GPU variants Qwen3-ASR 1.7B (4.4 GiB at bf16 and 1 GiB of working memory) and Qwen3-TTS 1.7B (4.2 GiB
/// on a GPU, its codec at f32, and 1.5 GiB) with the embedder (1.1 GiB and 1 GiB), 13.2 GiB in all, laid on two GPUs
/// as TTS on one and ASR with the embedder on the other: the larger, 7.5 GiB, rounded up.
pub const RESERVE_OTHERS: u64 = 8 * GIB;

/// The most contexts a plan chooses by itself: each takes its caches for the whole context and its states, and a
/// step of more callers than this gains little on the reference box (plans/archive/Qwen4-Local.md §4 S4).
pub const MAX_AUTO_CONTEXTS: usize = 8;

/// The contexts a config holds on the device: its own number, else 1 (what [`Plan::new`] tries first).
fn contexts_of(config: &PlacementConfig) -> usize {
    config.contexts.unwrap_or(1).max(1)
}

/// The positions the caches hold: the context's, for each context on the device.
fn cached_tokens(config: &PlacementConfig) -> u64 {
    config.context as u64 * contexts_of(config) as u64
}

/// The attention caches of every context: the layers' (with QSA's block keys) and the MTP block's where it loads.
fn caches(config: &PlacementConfig, sizes: &ModelSizes) -> u64 {
    let tokens = cached_tokens(config);
    let mtp = if config.mtp {
        cache_bytes(config, sizes.mtp_kv_per_token) * tokens
    } else {
        0
    };
    (cache_bytes(config, sizes.kv_per_token) + sizes.layer_index_per_token.iter().sum::<u64>()) * tokens + mtp
}

/// The recurrent states a context past the first holds in a batched step: as `ml/qwen4.js` keeps it, its empty one, its
/// snapshot where the messages end and its own, and those the step makes: one, or with the block one for the pending
/// token and each draft, which their check records. The first context's are within what the working area is calibrated to.
fn step_states(config: &PlacementConfig) -> u64 {
    3 + if config.mtp { 1 + config.drafts as u64 } else { 1 }
}

/// The most rows a call of the model runs: a prompt's chunk and, beside it, each context's pending token and drafts (a
/// prompt run a piece a step takes the chunk less those, but at least half of it: `Context::step_many`). None counted
/// for a chunk of 0, a prompt run whole, which no working area bounds.
fn working_rows(config: &PlacementConfig) -> u64 {
    if config.prefill_chunk == 0 {
        return 0;
    }
    (config.prefill_chunk + contexts_of(config) * (1 + super::context::MAX_DRAFTS)) as u64
}

/// What a step of `contexts` contexts takes on a GPU beyond what the model holds there: its working area, the run's
/// own ([`RUNTIME`]) and the pool's ([`POOL_SLACK`]).
pub fn working_bytes(config: &PlacementConfig, contexts: usize) -> u64 {
    let at = PlacementConfig {
        contexts: Some(contexts),
        ..config.clone()
    };
    let slack = if contexts > 1 && config.device.starts_with("cuda") {
        POOL_SLACK
    } else {
        0
    };
    WORK_PER_TOKEN * working_rows(&at) + RUNTIME + slack
}

/// What the contexts past the first add of a layer's recurrent state `state`.
fn more_states(config: &PlacementConfig, state: u64) -> u64 {
    state * step_states(config) * (contexts_of(config) as u64 - 1)
}

/// The MTP block on the device, with its cache for the context, where the config loads it.
fn mtp_bytes(config: &PlacementConfig, sizes: &ModelSizes) -> u64 {
    if config.mtp {
        sizes.mtp + cache_bytes(config, sizes.mtp_kv_per_token) * cached_tokens(config)
    } else {
        0
    }
}

/// What the device holds whatever the experts' placement: the dense weights, the caches of every context (with the MTP
/// block's, [`caches`]), the states (with those of the contexts past the first), the working area, the run's own and
/// the MTP block.
fn fixed_bytes(config: &PlacementConfig, sizes: &ModelSizes) -> u64 {
    sizes.dense
        + caches(config, sizes)
        + sizes.state
        + more_states(config, sizes.state)
        + working_bytes(config, contexts_of(config))
        + sizes.mtp * u64::from(config.mtp)
}

impl Plan {
    /// Places `sizes` within `config`'s budget, or the device's `free` memory less the reserve. An error when the
    /// dense weights and the working area alone do not fit. With no `contexts` in the config, as many contexts as fit
    /// beside the weights the plan of one context puts on the device ([`Plan::with_contexts`]).
    pub fn new(config: &PlacementConfig, sizes: &ModelSizes, free: Option<u64>) -> Result<Self> {
        Self::with_contexts(config, |config| Self::new_at(config, sizes, free))
    }

    /// `place` at the config's contexts; with none set, at the most contexts (1 to [`MAX_AUTO_CONTEXTS`]) that leave
    /// room for others (the user, 2026-12-12): every layer where the plan of one context puts it (no experts moved
    /// off the device, no layer moved to the second GPU), and on each GPU it uses [`PlacementConfig::reserve_others`]
    /// free for the other models. The memory the weights leave goes to more conversations, never the weights nor the
    /// other models' room to make room for them; the first context is not held to the reserve, nor are
    /// [`PlacementConfig::contexts_least`], which are what "one" is here where they fit.
    fn with_contexts(config: &PlacementConfig, place: impl Fn(&PlacementConfig) -> Result<Plan>) -> Result<Plan> {
        if config.contexts.is_some() {
            return place(config);
        }
        let at = |n: usize| PlacementConfig {
            contexts: Some(n),
            ..config.clone()
        };
        let one = match place(&at(config.contexts_least.clamp(1, MAX_AUTO_CONTEXTS))) {
            Err(_) if config.contexts_least > 1 => place(&at(1))?,
            least => least?,
        };
        // one context is not held to the reserve, so it says none kept
        let mut best = Plan {
            contexts_chosen: true,
            ..one.clone()
        };
        for n in one.contexts + 1..=MAX_AUTO_CONTEXTS {
            let limit = match place(&at(n)) {
                Err(_) => Some(ContextsLimit::NoRoom),
                Ok(plan) if plan.cpu_expert_layers > one.cpu_expert_layers => Some(ContextsLimit::ExpertsOff),
                Ok(plan) if plan.second_layers > one.second_layers => Some(ContextsLimit::LayerToSecond),
                Ok(plan) if !plan.leaves(config.reserve_others) => Some(ContextsLimit::Reserve(config.reserve_others)),
                Ok(plan) => {
                    best = Plan {
                        contexts_chosen: true,
                        reserve_others: config.reserve_others,
                        ..plan
                    };
                    None
                }
            };
            if limit.is_some() {
                best.contexts_limit = limit;
                break;
            }
        }
        Ok(best)
    }

    /// Whether what it puts on the device, and on the second GPU where it puts layers there, leaves `room` of each
    /// one's budget free (a plan with its layers on the CPU given by the config is not held to its budget by
    /// [`Plan::new`]).
    fn leaves(&self, room: u64) -> bool {
        let device = self.fixed + self.device_experts + self.prompt_copy;
        let second = self.second_layers == 0 || self.second_used.saturating_add(room) <= self.second_budget;
        device.saturating_add(room) <= self.budget && second
    }

    /// This plan with the config's vision tower in what it leaves free: kept on the second GPU, else on the device, else
    /// in RAM and copied to the device for an image. Nothing runs on the device meanwhile, so an image may take the room
    /// kept there to copy a layer up, the working area and the reserve. On a GPU whose memory is the system's
    /// (`shares_ram`) it is kept or runs on the CPU.
    #[must_use]
    pub fn with_vision(mut self, config: &PlacementConfig, sizes: &ModelSizes, shares_ram: bool) -> Plan {
        let Some(vision) = config.vision else { return self };
        let room = vision.room(config.device.starts_with("vulkan"));
        // Vulkan peers with no decoder layers have no entry in the loaded
        // model's GPU accounting, even if the caller named one explicitly.
        let second_free = self.second_budget.saturating_sub(self.second_used);
        let on_device = config.device != "cpu";
        let place = match &config.second_device {
            _ if !on_device => VisionPlace::Cpu,
            Some(second) if second_free >= room && (self.second_layers > 0 || !second.starts_with("vulkan")) => {
                VisionPlace::Kept(second.clone())
            }
            _ if self.device_free() >= room => VisionPlace::Kept(config.device.clone()),
            _ if shares_ram => VisionPlace::Cpu,
            _ => {
                let free =
                    self.device_free() + self.prompt_copy + WORK_PER_TOKEN * working_rows(config) + config.reserve;
                let short = (room + VISION_MARGIN).saturating_sub(free);
                let mut got = 0;
                let moves = sizes.experts[self.second_layers.max(self.cpu_expert_layers)..]
                    .iter()
                    .take_while(|&&layer| {
                        let more = got < short;
                        got += layer * u64::from(more);
                        more
                    })
                    .count();
                if got >= short {
                    VisionPlace::Copied {
                        device: config.device.clone(),
                        moves,
                    }
                } else {
                    VisionPlace::Cpu
                }
            }
        };
        self.vision = Some((place, vision));
        self
    }

    /// What it puts on the device and on the second GPU besides the layers' experts (`experts`, each layer's) and the
    /// `working` area: the other weights, the caches and the states.
    pub fn besides_experts(&self, working: u64, experts: impl Iterator<Item = u64>) -> (u64, u64) {
        let second: u64 = experts.take(self.second_layers).sum();
        let on_second = self.second_used.saturating_sub(working + second);
        (self.fixed.saturating_sub(working), on_second)
    }

    /// What it leaves free of the device's budget.
    pub fn device_free(&self) -> u64 {
        self.budget
            .saturating_sub(self.fixed + self.device_experts + self.prompt_copy)
    }

    /// What it leaves free of the second GPU's budget, where it puts layers there.
    pub fn second_free(&self) -> Option<u64> {
        (self.second_layers > 0).then(|| self.second_budget.saturating_sub(self.second_used))
    }

    /// [`Plan::new`] at the config's contexts.
    fn new_at(config: &PlacementConfig, sizes: &ModelSizes, free: Option<u64>) -> Result<Self> {
        let layers = sizes.experts.len();
        let budget = match (config.device_memory, free) {
            (Some(b), _) => b,
            (None, Some(f)) => f.saturating_sub(config.reserve),
            (None, None) => {
                return Err(Error::Device(
                    "the device's free memory is not known: give the placement a device_memory".to_string(),
                ));
            }
        };
        let fixed = fixed_bytes(config, sizes);
        if fixed > budget {
            return Err(Error::Device(format!(
                "Qwen4's dense weights, cache and working area need {:.1} GB of the device's memory, which has {:.1} GB \
                 for it",
                fixed as f64 / GIB as f64,
                budget as f64 / GIB as f64
            )));
        }
        // Room to copy up the largest layer that could be on the CPU and does not run prompts there.
        let largest = sizes
            .experts
            .iter()
            .zip(&sizes.cpu_prompts)
            .filter(|(_, &cpu)| !cpu)
            .map(|(&e, _)| e)
            .max()
            .unwrap_or(0);
        let cpu_layers = match config.cpu_expert_layers {
            Some(n) => n.min(layers),
            None => {
                // From the last layer down, while the experts fit with room left to copy one CPU layer up.
                let mut on_device = 0u64;
                let mut first_on_device = layers;
                for l in (0..layers).rev() {
                    let copy = if l > 0 { largest } else { 0 };
                    if fixed + on_device + sizes.experts[l] + copy > budget {
                        break;
                    }
                    on_device += sizes.experts[l];
                    first_on_device = l;
                }
                first_on_device
            }
        };
        let device_experts: u64 = sizes.experts[cpu_layers..].iter().sum();
        let host_experts: u64 = sizes.experts[..cpu_layers].iter().sum();
        Ok(Plan {
            layers,
            cpu_expert_layers: cpu_layers,
            budget,
            fixed,
            device_experts,
            host_experts,
            prompt_copy: if cpu_layers > 0 { largest } else { 0 },
            second_layers: 0,
            second_used: 0,
            second_budget: 0,
            contexts: contexts_of(config),
            contexts_chosen: false,
            cache: caches(config, sizes),
            reserve_others: 0,
            contexts_limit: None,
            vision: None,
        })
    }

    /// Places `sizes` on a GPU that shares the system's RAM: whole, or an error with the numbers, since experts left to
    /// the CPU would take the same RAM. The budget is the config's, else the lesser of the device's `free` memory (its
    /// working set's) less the reserve and what the system has `available` with [`SHARED_SLACK`]. With no `contexts` in
    /// the config, as many as fit beside the whole model ([`Plan::new`]).
    pub fn shared(
        config: &PlacementConfig,
        sizes: &ModelSizes,
        free: Option<u64>,
        available: Option<u64>,
    ) -> Result<Self> {
        Self::with_contexts(config, |config| Self::shared_at(config, sizes, free, available))
    }

    /// [`Plan::shared`] at the config's contexts.
    fn shared_at(
        config: &PlacementConfig,
        sizes: &ModelSizes,
        free: Option<u64>,
        available: Option<u64>,
    ) -> Result<Self> {
        let budget = match (config.device_memory, free, available) {
            (Some(b), _, _) => b,
            (None, None, None) => {
                return Err(Error::Device(
                    "neither the device's nor the system's free memory is known: give the placement a device_memory"
                        .to_string(),
                ));
            }
            (None, free, available) => free
                .map_or(u64::MAX, |f| f.saturating_sub(config.reserve))
                .min(available.map_or(u64::MAX, |a| a.saturating_add(SHARED_SLACK))),
        };
        let fixed = fixed_bytes(config, sizes);
        let device_experts: u64 = sizes.experts.iter().sum();
        if fixed + device_experts > budget {
            let gb = |b: u64| b as f64 / GIB as f64;
            return Err(Error::Device(format!(
                "Qwen4 needs {:.1} GB of memory here, and {:.1} GB is to be had ({} of the GPU's working set free, {} of \
                 RAM available): close other programs, or lower its context (max_tokens), hold its cache at fp8 \
                 (kv_cache), draft no tokens (mtp_drafts 0) or keep the first layers' experts on the CPU \
                 (cpu_expert_layers)",
                gb(fixed + device_experts),
                gb(budget),
                free.map_or("an unknown amount".to_string(), |f| format!("{:.1} GB", gb(f))),
                available.map_or("an unknown amount".to_string(), |a| format!("{:.1} GB", gb(a))),
            )));
        }
        Ok(Plan {
            layers: sizes.experts.len(),
            cpu_expert_layers: 0,
            budget,
            fixed,
            device_experts,
            host_experts: 0,
            prompt_copy: 0,
            second_layers: 0,
            second_used: 0,
            second_budget: 0,
            contexts: contexts_of(config),
            contexts_chosen: false,
            cache: caches(config, sizes),
            reserve_others: 0,
            contexts_limit: None,
            vision: None,
        })
    }

    /// Places `sizes` on two GPUs: on the device all the layers it has room for, from the last down, with the output
    /// head and the weights outside the layers; the first layers whole on the second GPU (`second_free` its free
    /// memory, less the reserve). The device takes as many as it can since it is meant to be the faster card; the
    /// residual then crosses between them once a forward pass. If an automatic Vulkan split does not fit, try the
    /// single-card plan with experts in RAM. An explicit split must fit.
    /// With no `contexts` in the config, as many as the two hold beside the whole model ([`Plan::new`]).
    pub fn split(
        config: &PlacementConfig,
        sizes: &ModelSizes,
        free: Option<u64>,
        second_free: Option<u64>,
    ) -> Result<Self> {
        let split = Self::with_contexts(config, |config| Self::split_at(config, sizes, free, second_free));
        match split {
            Err(error) if config.auto_vulkan_second => {
                let plan = Self::new(config, sizes, free).map_err(|_| error)?;
                tracing::info!("Qwen4: no room for an automatic Vulkan split, keeping experts in RAM");
                Ok(plan)
            }
            other => other,
        }
    }

    /// [`Plan::split`] at the config's contexts.
    fn split_at(
        config: &PlacementConfig,
        sizes: &ModelSizes,
        free: Option<u64>,
        second_free: Option<u64>,
    ) -> Result<Self> {
        let layers = sizes.experts.len();
        let budget = match (config.device_memory, free) {
            (Some(b), _) => b,
            (None, Some(f)) => f.saturating_sub(config.reserve),
            (None, None) => {
                return Err(Error::Device(
                    "the device's free memory is not known: give the placement a device_memory".to_string(),
                ));
            }
        };
        let second_budget = second_free.unwrap_or(0).saturating_sub(config.reserve);
        let context = cached_tokens(config);
        let layer = |l: usize| {
            sizes.layer_dense[l]
                + sizes.experts[l]
                + (cache_bytes(config, sizes.layer_kv_per_token[l]) + sizes.layer_index_per_token[l]) * context
                + sizes.layer_state[l]
                + more_states(config, sizes.layer_state[l])
        };
        let working = working_bytes(config, contexts_of(config));
        let outside = sizes.dense - sizes.layer_dense.iter().sum::<u64>() + mtp_bytes(config, sizes);
        // From the last layer down, while they fit on the device.
        let mut used = outside + working;
        let mut first = layers;
        while first > 0 && used + layer(first - 1) <= budget {
            used += layer(first - 1);
            first -= 1;
        }
        let second_used = if first > 0 {
            working + (0..first).map(layer).sum::<u64>()
        } else {
            0
        };
        if used > budget || second_used > second_budget {
            return Err(Error::Device(format!(
                "Qwen4 needs {:.1} GB of the device's memory and {:.1} GB of {}, which have {:.1} and {:.1} GB for it",
                used as f64 / GIB as f64,
                second_used as f64 / GIB as f64,
                config.second_device.as_deref().unwrap_or("the second GPU"),
                budget as f64 / GIB as f64,
                second_budget as f64 / GIB as f64
            )));
        }
        Ok(Plan {
            layers,
            cpu_expert_layers: 0,
            budget,
            fixed: outside + working + (first..layers).map(|l| layer(l) - sizes.experts[l]).sum::<u64>(),
            device_experts: sizes.experts[first..].iter().sum(),
            host_experts: 0,
            prompt_copy: 0,
            second_layers: first,
            second_used,
            second_budget,
            contexts: contexts_of(config),
            contexts_chosen: false,
            cache: caches(config, sizes),
            reserve_others: 0,
            contexts_limit: None,
            vision: None,
        })
    }

    /// The contexts as a phrase: `2 contexts (chosen from the free memory, 8.0 GB left for other models)`.
    fn contexts_text(&self) -> String {
        format!(
            "{} context{}{}",
            self.contexts,
            if self.contexts == 1 { "" } else { "s" },
            match (self.contexts_chosen, self.contexts_limit) {
                (false, _) => String::new(),
                (true, _) if self.reserve_others > 0 => format!(
                    " (chosen from the free memory, {:.1} GiB a GPU kept for other models)",
                    self.reserve_others as f64 / GIB as f64
                ),
                (true, Some(limit)) => format!(" (chosen: {})", limit.text(self.contexts + 1)),
                (true, None) => " (chosen from the free memory)".to_string(),
            }
        )
    }

    /// Where the vision tower is, in words.
    pub fn vision_text(&self) -> Option<String> {
        self.vision.as_ref().map(|(place, sizes)| place.text(*sizes))
    }

    /// The plan as one line of GiB.
    pub fn describe(&self) -> String {
        let images = self.vision_text().map_or(String::new(), |text| format!("; {text}"));
        self.describe_text() + &images
    }

    fn describe_text(&self) -> String {
        let gib = |b: u64| b as f64 / GIB as f64;
        if let Some(second_free) = self.second_free() {
            return format!(
                "budget {:.1} GiB: fixed {:.1} GiB and experts {:.1} GiB on the device ({:.1} GiB free), the first {} layers whole on the second GPU ({:.1} GiB there, {:.1} GiB free); {}, their caches {:.1} GiB",
                gib(self.budget),
                gib(self.fixed),
                gib(self.device_experts),
                gib(self.device_free()),
                self.second_layers,
                gib(self.second_used),
                gib(second_free),
                self.contexts_text(),
                gib(self.cache)
            );
        }
        format!(
            "budget {:.1} GiB: fixed {:.1} GiB, experts {:.1} GiB on the device ({} layers on the CPU, {:.1} GiB in RAM), {:.1} GiB to copy a CPU layer up for a prompt, {:.1} GiB free; {}, their caches {:.1} GiB",
            gib(self.budget),
            gib(self.fixed),
            gib(self.device_experts),
            self.cpu_expert_layers,
            gib(self.host_experts),
            gib(self.prompt_copy),
            gib(self.device_free()),
            self.contexts_text(),
            gib(self.cache)
        )
    }
}

#[cfg(test)]
#[path = "placement_tests.rs"]
mod tests;
