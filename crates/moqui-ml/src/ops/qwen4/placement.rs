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

//! Where a Qwen4 load puts its weights (plans/Qwen4-Local.md §5): a [`PlacementConfig`] (the device, its memory budget,
//! the context and prompt chunk to leave room for, overrides) and the model's sizes read from its GGUF's header
//! ([`ModelSizes`]) give a [`Plan`]: the dense weights, the state and a working area on the device, then as many
//! layers' routed experts as fit, from the last layer down; the rest stay on the CPU. With a second GPU the first
//! layers go there whole instead ([`Plan::split`]).
//!
//! A GPU that shares the system's RAM (a Mac's Metal) holds the whole model or the load is refused ([`Plan::shared`]).
//!
//! The working area per prompt token and the fixed reserve are calibrated on the reference box (an RTX 5070 Ti of 16
//! GB), and hold on an M1 Pro of 32 GB (plans/Qwen4-Metal.md); an 8 GB GPU is the other configuration it is meant for.

use std::path::Path;

use candle_core::quantized::gguf_file::Content;
use candle_core::quantized::GgmlDType;

use crate::error::{Error, Result};

const GIB: u64 = 1 << 30;

/// Bytes a prompt chunk's activations take on the device per token (the residual's four streams and their mixes, the
/// projections' outputs, the experts' per-choice rows, attention's scores), calibrated on the reference box.
pub const WORK_PER_TOKEN: u64 = 384 << 10;

/// Device memory the run takes beyond the weights, the cache and the working area: the kernels' modules and the
/// libraries' workspaces, loaded at first use (0.20-0.23 GiB measured on the reference box after a prompt).
pub const RUNTIME: u64 = GIB / 4;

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
    /// `cpu`, `cuda:N` or `metal` (`moqui_ml`'s device names); `auto` the best this binary has.
    pub device: String,
    /// Device memory the model may use; `None` for what the device has free less [`Self::reserve`].
    pub device_memory: Option<u64>,
    /// Device memory left alone: the driver's own use, its allocator's slack, other models.
    pub reserve: u64,
    /// Tokens the attention cache is sized for.
    pub context: usize,
    /// The contexts on the device at once, each with its caches for [`Self::context`] (others are parked in RAM).
    pub contexts: usize,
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
    /// A second GPU (`cuda:N`) that holds the first layers whole (their weights, experts and state), as many as the
    /// device has no room for; `None` to hold those layers' experts on the CPU.
    pub second_device: Option<String>,
    /// Whether to load the multi-token prediction block, to draft tokens: on the device, with its cache for the
    /// context ([`ModelSizes::mtp`]).
    pub mtp: bool,
    /// The attention cache's element type ([`KvCache`]).
    pub kv_cache: KvCache,
}

impl Default for PlacementConfig {
    fn default() -> Self {
        PlacementConfig {
            device: "auto".to_string(),
            device_memory: None,
            reserve: GIB / 2,
            context: 8192,
            contexts: 1,
            prefill_chunk: 512,
            cpu_expert_layers: None,
            engram_cache: 0,
            cpu_decode_threads: None,
            second_device: None,
            mtp: false,
            kv_cache: KvCache::Auto,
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
        let meta = |k: &str| -> Result<u64> {
            let key = format!("qwen4exp.{k}");
            content
                .metadata
                .get(&key)
                .and_then(|v| v.to_u32().ok())
                .map(u64::from)
                .ok_or_else(|| Error::format(body, format!("no {key}")))
        };
        let layers = (meta("block_count")? - meta("nextn_predict_layers").unwrap_or(0)) as usize;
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
            let elems = info.shape.elem_count() as u64;
            let stored = elems / info.ggml_dtype.block_size() as u64 * info.ggml_dtype.type_size() as u64;
            let layer: Option<usize> = name
                .strip_prefix("blk.")
                .and_then(|r| r.split('.').next())
                .and_then(|n| n.parse().ok());
            // The MTP block (counted apart) and the token table (read a row at a time on the host) are not on the
            // device with the layers; QSA's indexers are, in the layers' weights.
            if layer.is_some_and(|l| l >= layers) && !name.contains(".indexer.") {
                let dequantized = matches!(info.ggml_dtype, GgmlDType::F32 | GgmlDType::F16 | GgmlDType::BF16);
                sizes.mtp += if dequantized && !name.contains("_exps.") {
                    elems * 4
                } else {
                    stored
                };
            }
            if layer.is_some_and(|l| l >= layers) || name == "token_embd.weight" {
                continue;
            }
            match (layer, name.contains("_exps.")) {
                (Some(l), true) => {
                    sizes.experts[l] += stored;
                    let which = ["ffn_gate_exps", "ffn_up_exps", "ffn_down_exps"]
                        .iter()
                        .position(|w| name.contains(w));
                    if let Some(w) = which {
                        dtypes[l][w] = Some(info.ggml_dtype);
                    }
                }
                _ => {
                    let dequantized = matches!(info.ggml_dtype, GgmlDType::F32 | GgmlDType::F16 | GgmlDType::BF16);
                    let size = if dequantized { elems * 4 } else { stored };
                    sizes.dense += size;
                    if let Some(l) = layer {
                        sizes.layer_dense[l] += size;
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
        let listed: Option<Vec<bool>> = content
            .metadata
            .get("qwen4exp.attention.recurrent_layers")
            .and_then(|v| v.to_vec().ok())
            .and_then(|v| v.iter().map(|b| b.to_bool().ok()).collect());
        let recurrent = |l: usize| match &listed {
            Some(r) => r.get(l).copied().unwrap_or(false),
            None => !(l + 1).is_multiple_of(interval),
        };
        let (kv_heads, head) = (meta("attention.head_count_kv")?, meta("attention.key_length")?);
        let (v_heads, state) = (meta("ssm.time_step_rank")?, meta("ssm.state_size")?);
        let channels = 2 * meta("ssm.group_count")? * state + v_heads * state;
        let index_dim = meta("attention.indexer.key_length").unwrap_or(0);
        let compress: Vec<u64> = content
            .metadata
            .get("qwen4exp.attention.compress_ratios")
            .and_then(|v| v.to_vec().ok())
            .map(|v| v.iter().map(|r| r.to_i32().map_or(0, |r| r.max(0) as u64)).collect())
            .unwrap_or_default();
        for l in 0..layers {
            if recurrent(l) {
                sizes.layer_state[l] = (v_heads * state * state + 3 * channels) * 4;
            } else {
                sizes.layer_kv_per_token[l] = 2 * kv_heads * head * 4;
                if let Some(&block) = compress.get(l).filter(|&&b| b > 0) {
                    sizes.layer_index_per_token[l] = index_dim * 4 / block;
                }
            }
        }
        sizes.kv_per_token = sizes.layer_kv_per_token.iter().sum();
        if meta("nextn_predict_layers").unwrap_or(0) > 0 {
            sizes.mtp_kv_per_token = 2 * kv_heads * head * 4;
        }
        sizes.state = sizes.layer_state.iter().sum();
        Ok(sizes)
    }
}

/// A placement and the numbers it came from, to print and to tune.
#[derive(Debug, Clone, PartialEq)]
pub struct Plan {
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
}

/// A cache's bytes at f32 (`ModelSizes`' `kv_per_token`) at the config's cache type.
pub fn cache_bytes(config: &PlacementConfig, at_f32: u64) -> u64 {
    at_f32 / 4 * config.kv_cache.bytes()
}

/// The positions the caches hold: the context's, for each context on the device.
fn cached_tokens(config: &PlacementConfig) -> u64 {
    config.context as u64 * config.contexts.max(1) as u64
}

/// The recurrent states a context past the first holds in a batched step: its own, and those its check of drafts
/// records (the pending token's and two drafts', `ml/qwen4.js`'s default; a step of 8 contexts ran out of memory
/// without them).
const STEP_STATES: u64 = 4;

/// What the contexts past the first add of a layer's recurrent state `state`.
fn more_states(config: &PlacementConfig, state: u64) -> u64 {
    state * STEP_STATES * (config.contexts.max(1) as u64 - 1)
}

/// The MTP block on the device, with its cache for the context, where the config loads it.
fn mtp_bytes(config: &PlacementConfig, sizes: &ModelSizes) -> u64 {
    if config.mtp {
        sizes.mtp + cache_bytes(config, sizes.mtp_kv_per_token) * cached_tokens(config)
    } else {
        0
    }
}

/// What the device holds whatever the experts' placement: the dense weights, the caches, the states, the working area,
/// the run's own and the MTP block.
fn fixed_bytes(config: &PlacementConfig, sizes: &ModelSizes) -> u64 {
    sizes.dense
        + (cache_bytes(config, sizes.kv_per_token) + sizes.layer_index_per_token.iter().sum::<u64>())
            * cached_tokens(config)
        + sizes.state
        + more_states(config, sizes.state)
        + WORK_PER_TOKEN * config.prefill_chunk as u64
        + RUNTIME
        + mtp_bytes(config, sizes)
}

impl Plan {
    /// Places `sizes` within `config`'s budget, or the device's `free` memory less the reserve. An error when the
    /// dense weights and the working area alone do not fit.
    pub fn new(config: &PlacementConfig, sizes: &ModelSizes, free: Option<u64>) -> Result<Self> {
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
                "Qwen4's dense weights, cache and working area need {:.1} GB of the device, which has {:.1} GB for it",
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
            cpu_expert_layers: cpu_layers,
            budget,
            fixed,
            device_experts,
            host_experts,
            prompt_copy: if cpu_layers > 0 { largest } else { 0 },
            second_layers: 0,
            second_used: 0,
        })
    }

    /// Places `sizes` on a GPU that shares the system's RAM: whole, or an error with the numbers, since experts left to
    /// the CPU would take the same RAM. The budget is the config's, else the lesser of the device's `free` memory (its
    /// working set's) less the reserve and what the system has `available` with [`SHARED_SLACK`].
    pub fn shared(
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
                 (kv_cache) or draft no tokens (mtp_drafts 0)",
                gb(fixed + device_experts),
                gb(budget),
                free.map_or("an unknown amount".to_string(), |f| format!("{:.1} GB", gb(f))),
                available.map_or("an unknown amount".to_string(), |a| format!("{:.1} GB", gb(a))),
            )));
        }
        Ok(Plan {
            cpu_expert_layers: 0,
            budget,
            fixed,
            device_experts,
            host_experts: 0,
            prompt_copy: 0,
            second_layers: 0,
            second_used: 0,
        })
    }

    /// Places `sizes` on two GPUs: on the device all the layers it has room for, from the last down, with the output
    /// head and the weights outside the layers; the first layers whole on the second GPU (`second_free` its free
    /// memory, less the reserve). The device takes as many as it can since it is meant to be the faster card; the
    /// residual then crosses between them once a forward pass. An error when the two do not hold the model together.
    pub fn split(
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
        let working = WORK_PER_TOKEN * config.prefill_chunk as u64 + RUNTIME;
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
                "Qwen4 needs {:.1} GB of the device and {:.1} GB of {}, which have {:.1} and {:.1} GB for it",
                used as f64 / GIB as f64,
                second_used as f64 / GIB as f64,
                config.second_device.as_deref().unwrap_or("the second GPU"),
                budget as f64 / GIB as f64,
                second_budget as f64 / GIB as f64
            )));
        }
        Ok(Plan {
            cpu_expert_layers: 0,
            budget,
            fixed: outside + working + (first..layers).map(|l| layer(l) - sizes.experts[l]).sum::<u64>(),
            device_experts: sizes.experts[first..].iter().sum(),
            host_experts: 0,
            prompt_copy: 0,
            second_layers: first,
            second_used,
        })
    }

    /// The plan as one line of GB.
    pub fn describe(&self) -> String {
        let gb = |b: u64| b as f64 / GIB as f64;
        if self.second_layers > 0 {
            return format!(
                "budget {:.1} GB: fixed {:.1} GB and experts {:.1} GB on the device, the first {} layers whole on the second GPU ({:.1} GB there)",
                gb(self.budget),
                gb(self.fixed),
                gb(self.device_experts),
                self.second_layers,
                gb(self.second_used)
            );
        }
        format!(
            "budget {:.1} GB: fixed {:.1} GB, experts {:.1} GB on the device ({} layers on the CPU, {:.1} GB in RAM), {:.1} GB to copy a CPU layer up for a prompt",
            gb(self.budget),
            gb(self.fixed),
            gb(self.device_experts),
            self.cpu_expert_layers,
            gb(self.host_experts),
            gb(self.prompt_copy)
        )
    }
}

#[cfg(test)]
#[path = "placement_tests.rs"]
mod tests;
