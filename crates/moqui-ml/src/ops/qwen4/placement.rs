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
//! layers' routed experts as fit, from the last layer down; the rest stay on the CPU.
//!
//! The working area per prompt token and the fixed reserve are calibrated on the reference box (an RTX 5070 Ti of 16
//! GB); an 8 GB GPU and an M1 Pro's Metal (about 24 of its 32 GB) are the other configurations it is meant for.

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
    /// A second GPU (`cuda:N`) for the experts the main device has no room for, in place of the CPU; `None` for the
    /// CPU.
    pub expert_device: Option<String>,
}

impl Default for PlacementConfig {
    fn default() -> Self {
        PlacementConfig {
            device: "auto".to_string(),
            device_memory: None,
            reserve: GIB / 2,
            context: 8192,
            prefill_chunk: 512,
            cpu_expert_layers: None,
            engram_cache: 0,
            cpu_decode_threads: None,
            expert_device: None,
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
    /// The attention cache per token (f32 keys and values of the full attention layers).
    pub kv_per_token: u64,
    /// The recurrent and convolution states of one sequence.
    pub state: u64,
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
            // The MTP block, the sparse attention's indexer and the token table (read a row at a time on the host)
            // are not on the device.
            if layer.is_some_and(|l| l >= layers) || name.contains(".indexer.") || name == "token_embd.weight" {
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
                    sizes.dense += if dequantized { elems * 4 } else { stored };
                }
            }
        }
        for (cpu, d) in sizes.cpu_prompts.iter_mut().zip(&dtypes) {
            if let [Some(g), Some(u), Some(dn)] = *d {
                *cpu = candle_core::quantized::QTensor::moe_swiglu_cpu_prompt_kernel(g, u, dn);
            }
        }
        let attention = layers as u64 / meta("full_attention_interval").unwrap_or(4);
        let (kv_heads, head) = (meta("attention.head_count_kv")?, meta("attention.key_length")?);
        sizes.kv_per_token = attention * 2 * kv_heads * head * 4;
        let recurrent = layers as u64 - attention;
        let (v_heads, state) = (meta("ssm.time_step_rank")?, meta("ssm.state_size")?);
        let channels = 2 * meta("ssm.group_count")? * state + v_heads * state;
        sizes.state = recurrent * (v_heads * state * state + 3 * channels) * 4;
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
    /// Where the experts the device has no room for are: a second GPU's name, or `None` for the CPU.
    pub expert_device: Option<String>,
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
        let fixed = sizes.dense
            + sizes.kv_per_token * config.context as u64
            + sizes.state
            + WORK_PER_TOKEN * config.prefill_chunk as u64
            + RUNTIME;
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
            expert_device: None,
        })
    }

    /// The plan as one line of GB.
    pub fn describe(&self) -> String {
        let gb = |b: u64| b as f64 / GIB as f64;
        format!(
            "budget {:.1} GB: fixed {:.1} GB, experts {:.1} GB on the device ({} layers on {}, {:.1} GB there), {:.1} GB to copy a CPU layer up for a prompt",
            gb(self.budget),
            gb(self.fixed),
            gb(self.device_experts),
            self.cpu_expert_layers,
            self.expert_device.as_deref().unwrap_or("the CPU"),
            gb(self.host_experts),
            gb(self.prompt_copy)
        )
    }
}

#[cfg(test)]
#[path = "placement_tests.rs"]
mod tests;
