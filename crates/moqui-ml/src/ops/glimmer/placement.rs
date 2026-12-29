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

//! Whole-layer placement for the catalog's Muse Glimmer 1.5 30B GGUFs (GL1/GL3). The same calculation
//! drives the preview and loader. The target alone uses a global cache, the drafter keeps local windows only.

use super::{Config, GlobalCache};
use crate::device::{device, device_name, gpu_memory, DeviceKind};
use crate::error::{Error, Result};
use crate::tensor::Device;
use moqui_ml_proto::types::{GlimmerDevice, PlanReport};
use serde_json::Value;
use std::path::{Path, PathBuf};
use std::sync::{Mutex, PoisonError};
use std::time::SystemTime;

const MIB: u64 = 1024 * 1024;
const LAYERS: usize = 52;

#[derive(Clone, Copy, Default)]
struct Allocation {
    bytes: u64,
    mapped: u64,
}

#[derive(Clone)]
pub(crate) struct Sizes {
    layers: [u64; LAYERS],
    target_mapped: u64,
    draft: Allocation,
    vision: Allocation,
}

#[derive(Clone, Copy, PartialEq, Eq)]
enum Part {
    Target,
    Draft,
    Vision,
}

#[derive(Clone, Copy, PartialEq, Eq)]
struct Memory {
    // Charge CPU allocations against the same budget on unified-memory devices.
    host: bool,
    // Only CPU placement counts compressed blocks against the host mapping budget.
    // On Metal they are already in the unified GPU total.
    cpu: bool,
    // CUDA and Metal convert IQ1_S to IQ1_M and each Q2_0 block to two Q4_0 blocks.
    repack: bool,
}

impl Memory {
    fn resident(self, name: &str, kind: u32, count: u64, packed: u64) -> Option<(u64, u64)> {
        // The BF16 embedding is read by row on the CPU. DFlash expands selectors and
        // convolution projections to f32 even when their files contain quantized blocks.
        Some(if name == "token_embd.weight" && kind == 30 {
            let table = count.checked_mul(2)?;
            // A discrete GPU leaves the mapped table on the host. A unified
            // GPU already includes it in its reported allocation.
            let mapped = if self.host && !self.cpu { 0 } else { table };
            (if self.host { table } else { 0 }, mapped)
        } else if !self.host
            && matches!(
                name,
                "selector_predecessor.weight" | "selector_successor.weight" | "v.position_embd.weight"
            )
        {
            (0, 0)
        } else if packed == 0 || name.starts_with("selector_") || name.ends_with("_conv_proj.weight") {
            (count.checked_mul(4)?, 0)
        } else if self.repack && kind == 19 {
            ((count / 256).checked_mul(56)?, 0)
        } else if self.repack && kind == 42 {
            ((count / 64).checked_mul(36)?, 0)
        } else {
            (packed, if self.cpu { packed } else { 0 })
        })
    }
}

/// The backends whose cache allocations differ from the plain sizes.
#[derive(Clone, Copy, PartialEq, Eq)]
enum Backend {
    Cuda,
    Metal,
    Other,
}

impl Backend {
    fn of(dev: &Device) -> Self {
        if dev.is_cuda() {
            Self::Cuda
        } else if dev.is_metal() {
            Self::Metal
        } else {
            Self::Other
        }
    }
}

type Measurement = ([u64; LAYERS], Allocation);

// The target and drafter each have a 13 MB tokenizer. Reuse their table counts across
// previews and retries at different free-memory budgets. Never hold this lock during I/O.
fn sizes_of(path: &Path, part: Part, memory: Memory) -> Option<Measurement> {
    type Key = (PathBuf, u64, SystemTime, Part, Memory);
    static READ: Mutex<Vec<(Key, Measurement)>> = Mutex::new(Vec::new());
    let meta = path.metadata().ok()?;
    if !meta.is_file() {
        return None;
    }
    let Ok(modified) = meta.modified() else {
        return measure(path, part, memory);
    };
    let key = (path.to_path_buf(), meta.len(), modified, part, memory);
    {
        let cache = READ.lock().unwrap_or_else(PoisonError::into_inner);
        if let Some((_, sizes)) = cache.iter().find(|(k, _)| k == &key) {
            return Some(*sizes);
        }
    }
    let sizes = measure(path, part, memory)?;
    let mut cache = READ.lock().unwrap_or_else(PoisonError::into_inner);
    if cache.len() >= 32 {
        cache.remove(0);
    }
    cache.push((key, sizes));
    Some(sizes)
}

// The first layers and input embedding move to the second GPU as one prefix. The output
// projection stays with the last layer. DASLab mixes block types even within a single layer.
fn measure(path: &Path, part: Part, memory: Memory) -> Option<Measurement> {
    let mut layers = [0u64; LAYERS];
    let mut allocation = Allocation::default();
    let mut embed = false;
    let mut head = false;
    let size = moqui_ml_meta::store::gguf::visit_tensors(path, |tensor| {
        let name = tensor.name;
        let at = match (part, name) {
            (Part::Target, "token_embd.weight") => {
                embed = true;
                0
            }
            (Part::Target, "output.weight") => {
                head = true;
                LAYERS - 1
            }
            (Part::Target, "output_norm.weight") => LAYERS - 1,
            (Part::Target, _) => name.strip_prefix("blk.")?.split_once('.')?.0.parse::<usize>().ok()?,
            _ => 0,
        };
        let (bytes, mapped) = memory.resident(name, tensor.kind, tensor.elements, tensor.bytes)?;
        let layer = layers.get_mut(at)?;
        *layer = layer.checked_add(bytes)?;
        allocation.bytes = allocation.bytes.checked_add(bytes)?;
        allocation.mapped = allocation.mapped.checked_add(mapped)?;
        Some(())
    })?;
    // Ignore incomplete or implausible tables. Bound even crafted totals before adding caches and scratch.
    if allocation.bytes == 0
        || allocation.bytes > 1 << 40
        || allocation.mapped > size
        || (part == Part::Target && (!embed || !head || layers.contains(&0)))
    {
        return None;
    }
    Some((layers, allocation))
}

impl Sizes {
    pub(crate) fn read(body: &Path, draft: Option<&Path>, vision: Option<&Path>, dev: &Device) -> Self {
        let memory = Memory {
            host: dev.is_cpu() || dev.is_metal() || crate::device::is_integrated_gpu(dev),
            cpu: dev.is_cpu(),
            repack: dev.is_cuda() || dev.is_metal(),
        };
        // Before download or for an unknown format reserve at least the original INT4 estimates.
        // A larger unrecognized file may also expand its half-precision weights to f32.
        let fallback = |path: &Path, min: u64| path.metadata().map_or(min, |m| min.max(2 * m.len().min(1 << 39)));
        let (layers, target) = sizes_of(body, Part::Target, memory).unwrap_or_else(|| {
            const HEAD: u64 = 202048 * 6656 * 144 / 256;
            let weight = fallback(body, 15_686_273_440);
            let mut layers = [(weight - 2 * HEAD).div_ceil(LAYERS as u64); LAYERS];
            layers[0] += HEAD;
            layers[LAYERS - 1] += HEAD;
            (layers, Allocation::default())
        });
        let companion = |path: Option<&Path>, part, min| {
            path.map_or_else(Allocation::default, |path| {
                sizes_of(path, part, memory).map_or_else(
                    || Allocation {
                        bytes: fallback(path, min),
                        mapped: 0,
                    },
                    |(_, allocation)| allocation,
                )
            })
        };
        Self {
            layers,
            target_mapped: target.mapped,
            draft: companion(draft, Part::Draft, 2304 * MIB),
            vision: companion(vision, Part::Vision, 8192 * MIB),
        }
    }

    /// Match glimmer.js's file selection for placement before the model has loaded.
    pub(crate) fn preview(dir: &Path, files: &[String], settings: &Value, dev: &Device) -> Option<Self> {
        let file = |prefix: &str| {
            let name = files
                .iter()
                .find(|f| f.starts_with(prefix) && f.ends_with(".gguf") && Path::new(f).components().count() == 1)?;
            let path = dir.join(name);
            match path.canonicalize() {
                Ok(real) => (real.is_file() && real.starts_with(dir.canonicalize().ok()?)).then_some(real),
                Err(e) if e.kind() == std::io::ErrorKind::NotFound => Some(path),
                Err(_) => None,
            }
        };
        let body = file("Muse-Glimmer-")?;
        let draft = file("dflash-").filter(|_| settings.get("drafts").and_then(Value::as_f64) != Some(0.0));
        let vision = file("mmproj-").filter(|_| settings.get("vision").and_then(Value::as_bool) != Some(false));
        Some(Self::read(&body, draft.as_deref(), vision.as_deref(), dev))
    }

    pub(crate) fn mapped_bytes(&self, vision: bool) -> u64 {
        self.target_mapped + self.draft.mapped + if vision { self.vision.mapped } else { 0 }
    }

    pub(crate) fn omit_vision(&mut self) {
        self.vision = Allocation::default();
    }
}

pub(crate) fn total(d: &GlimmerDevice) -> u64 {
    d.weights + d.global_kv + d.window_kv + d.working + d.drafter + d.vision
}

fn budget(dev: &Device, others: &[(String, i64)], reserve: u64) -> Result<u64> {
    if dev.is_cpu() {
        return Ok(u64::MAX);
    }
    let name = device_name(dev);
    let free = gpu_memory(dev)
        .and_then(|m| m.available_bytes)
        .ok_or_else(|| Error::Device(format!("no memory reading for {name}")))?;
    let taken = others
        .iter()
        .filter(|(on, _)| on == &name)
        .fold(0i64, |sum, (_, n)| sum.saturating_add(*n));
    Ok(free
        .saturating_add_signed(taken.saturating_neg())
        .saturating_sub(reserve))
}

// Candle's Metal pool rounds a buffer it allocates empty, as each cache and scratch tensor is, up to a
// power of two (metal_backend/device.rs, buf_size). Uploaded and mapped weights keep their own size.
const fn pooled(bytes: u64, metal: bool) -> u64 {
    if metal {
        bytes.next_power_of_two()
    } else {
        bytes
    }
}

// Bytes per global layer per slot and temporary bytes per GPU. CUDA tensor-core
// attention converts the live FP8 prefix to FP16, rounded up to a 16-position tile.
// Sealed INT4 pages are uploaded, so only the open chunk and the scratch come from Metal's pool.
fn cache_size(kind: GlobalCache, context: u64, chunk: u64, unit: u64, dev: Backend) -> (u64, u64, &'static str) {
    let metal = dev == Backend::Metal;
    match kind {
        GlobalCache::Native => (
            pooled(512 * unit * context, metal),
            0,
            if unit == 4 { "f32" } else { "f16" },
        ),
        GlobalCache::Fp8 => (
            pooled(512 * context, metal),
            if dev == Backend::Cuda {
                context.next_multiple_of(16) * 512 * 2
            } else {
                0
            },
            "fp8",
        ),
        GlobalCache::Int4 => (
            512 * (context * 20 / 32) + pooled(512 * unit * chunk, metal),
            pooled(context * 512 * unit, metal),
            "int4",
        ),
    }
}

// 128 MiB of packed keys and values, 2 KV heads × 128 elements × 2 bytes per half.
pub(super) const VULKAN_FP8_POSITIONS: usize = 131072;

// One scratch buffer shared across layers on each Vulkan device. Dense FP8
// prompts convert a live prefix up to 128 MiB, then read FP8 in place. Short
// decode steps use the same allocation for up to 4 MiB of partial sums.
fn vulkan_scratch(kind: GlobalCache, context: u64, chunk: u64) -> u64 {
    let decode = if context > 1024 { 4 * MIB } else { 0 };
    if matches!(kind, GlobalCache::Fp8) && chunk >= 32 && context >= 32 {
        decode.max(
            (context * 1024)
                .next_power_of_two()
                .min(VULKAN_FP8_POSITIONS as u64 * 1024),
        )
    } else {
        decode
    }
}

/// Glimmer uses groups of 32 in an asymmetric INT4 cache with two half precision coefficients per group.
/// The transfer scratch holds one unpacked global layer on each device. A rejected draft rewinds within
/// the active chunk on each layer, so no committed chunk ever has to be repacked.
pub(crate) fn plan(
    settings: &Value,
    dev: &Device,
    others: &[(String, i64)],
    sizes: &Sizes,
) -> Result<(Config, PlanReport)> {
    let number = |name: &str, default: u64, low: u64, high: u64| -> Result<u64> {
        let Some(n) = settings.get(name) else {
            return Ok(default);
        };
        match n.as_f64() {
            Some(n) if n.fract() == 0.0 && n >= low as f64 && n <= high as f64 => Ok(n as u64),
            _ => Err(Error::invalid(
                "Glimmer",
                format!("{name} must be an integer in {low}..={high}"),
            )),
        }
    };
    let context = number("max_tokens", 8192, 1, 1048576)?;
    let chunk = number("prefill_chunk", 512, 16, 4096)?;
    let contexts = number("contexts", 1, 1, 16)?;
    let reserve = number("reserve_mb", 512, 0, 65536)? * MIB;
    let prefer_primary = match settings
        .get("layer_split")
        .and_then(Value::as_str)
        .unwrap_or("balanced")
    {
        "primary" => true,
        "balanced" => false,
        other => return Err(Error::invalid("Glimmer", format!("unknown layer split {other}"))),
    };
    let name = device_name(dev);
    let body_budget = budget(dev, others, reserve)?;
    let unit = if dev.is_cpu() { 4 } else { 2 };
    let backend = Backend::of(dev);
    // One window layer's cache in one slot. The drafter's have four times the heads.
    let window = unit * 512 * context.min(2048 + chunk);
    let local = pooled(window, backend == Backend::Metal) * contexts;
    let draft_local = pooled(4 * window, backend == Backend::Metal) * contexts;
    let global_cache = match settings.get("kv_cache").and_then(Value::as_str).unwrap_or("auto") {
        "auto" | "f16" => GlobalCache::Native,
        "int4" => GlobalCache::Int4,
        "fp8" if !dev.is_cpu() => GlobalCache::Fp8,
        "fp8" => return Err(Error::invalid("Glimmer", "FP8 cache requires a GPU")),
        other => return Err(Error::invalid("Glimmer", format!("unknown global cache type {other}"))),
    };
    let (global, scratch, cache_name) = cache_size(global_cache, context, chunk, unit, backend);
    let scratch = if dev.is_vulkan() {
        scratch + vulkan_scratch(global_cache, context, chunk)
    } else {
        scratch
    };
    let global = contexts * global;
    let device_size = |device: String, n: u64, full: u64, weights: u64, main: bool| GlimmerDevice {
        device,
        weights,
        window_kv: (n - full) * local,
        global_kv: full * global,
        drafter: if main && sizes.draft.bytes != 0 {
            sizes.draft.bytes + 5 * draft_local
        } else {
            0
        },
        vision: if main { sizes.vision.bytes } else { 0 },
        working: 512 * MIB + chunk * 512 * 1024 + scratch,
    };
    let used = |split: u64| {
        device_size(
            name.clone(),
            52 - split,
            13 - split / 4,
            sizes.layers[split as usize..].iter().sum(),
            true,
        )
    };
    let mut report = PlanReport {
        device: name.clone(),
        context: context as usize,
        contexts: contexts as usize,
        layers: 52,
        budget: if dev.is_cpu() { 0 } else { body_budget },
        kv_cache: cache_name.to_string(),
        ..Default::default()
    };
    let mut split = None;
    let mut info = vec![];
    if total(&used(0)) > body_budget {
        let other = match settings.get("second_device").and_then(Value::as_str) {
            Some("none" | "") => None,
            None | Some("auto") => crate::device::other_gpus(dev).first().map(device_name),
            Some(name) => Some(name.to_string()),
        };
        if let Some(second) = other {
            let second = device(DeviceKind::parse(&second)?)?;
            if !(second.is_cuda() && dev.is_cuda() || second.is_vulkan() && dev.is_vulkan())
                || device_name(&second) == name
            {
                return Err(Error::invalid(
                    "Glimmer",
                    "a split needs two different CUDA or two different Vulkan GPUs",
                ));
            }
            let b = budget(&second, others, reserve)?;
            let other_size = |n: u64| {
                device_size(
                    device_name(&second),
                    n,
                    n / 4,
                    sizes.layers[..n as usize].iter().sum(),
                    false,
                )
            };
            let candidate = choose_split(prefer_primary, body_budget, b, |n| {
                (total(&used(n)), total(&other_size(n)))
            });
            if let Some(n) = candidate {
                let device = other_size(n);
                report.second_layers = n as usize;
                report.second_budget = b;
                report.second_used = total(&device);
                report.second_free = b - report.second_used;
                report.second_device = Some(device.device.clone());
                split = Some((
                    second.as_candle().cloned().unwrap_or(candle_core::Device::Cpu),
                    n as usize,
                ));
                info.push(device);
            }
        }
    }
    let body = used(report.second_layers as u64);
    report.fixed = total(&body);
    report.device_layers = 52 - report.second_layers;
    let vision = sizes.vision.bytes != 0;
    if vision {
        report.vision = Some(name.clone())
    }
    if report.fixed > body_budget {
        if vision {
            let mut text_sizes = sizes.clone();
            text_sizes.omit_vision();
            let (cfg, mut text) = plan(settings, dev, others, &text_sizes)?;
            text.text.push_str(", image tower omitted for lack of room");
            return Ok((cfg, text));
        }
        report.refused = Some(format!(
            "Glimmer needs {} MiB on one device, {} has {} MiB available and no fitting split was found",
            report.fixed / MIB,
            name,
            body_budget / MIB
        ));
    }
    report.device_free = report.budget.saturating_sub(report.fixed);
    info.insert(0, body);
    report.cache = info.iter().map(|d| d.global_kv + d.window_kv).sum();
    report.text = format!(
        "Glimmer, {contexts} × {context} tokens, {} global cache, {}",
        report.kv_cache,
        info.iter()
            .map(|d| format!("{} {} MiB", d.device, total(d) / MIB))
            .collect::<Vec<_>>()
            .join(", ")
    );
    report.glimmer = Some(info);
    Ok((
        Config {
            device: dev.as_candle().cloned().unwrap_or(candle_core::Device::Cpu),
            second: split,
            context: context as usize,
            chunk: chunk as usize,
            global_cache,
            map_weights: true,
        },
        report,
    ))
}

// Layers run sequentially. On asymmetric systems let the faster primary keep every layer that
// fits after accounting for cache, scratch, optional towers and the per-device reserve.
fn choose_split(primary: bool, first: u64, second: u64, sizes: impl Fn(u64) -> (u64, u64)) -> Option<u64> {
    (1..52)
        .filter_map(|n| {
            let (a, b) = sizes(n);
            (a <= first && b <= second).then_some((if primary { n } else { a.abs_diff(b) }, n))
        })
        .min()
        .map(|(_, n)| n)
}

#[test]
fn both_split_policies_respect_both_device_budgets() {
    let sizes = |n| (60 - n, n);
    assert_eq!(choose_split(true, 42, 40, sizes), Some(18));
    assert_eq!(choose_split(false, 42, 40, sizes), Some(30));
    assert_eq!(choose_split(false, 42, 19, sizes), Some(19));
    assert_eq!(choose_split(true, 42, 17, sizes), None);
}

#[test]
fn vulkan_reuses_bounded_attention_scratch() {
    assert_eq!(vulkan_scratch(GlobalCache::Fp8, 1 << 20, 512), 128 * MIB);
    assert_eq!(vulkan_scratch(GlobalCache::Fp8, 131072, 512), 128 * MIB);
    assert_eq!(vulkan_scratch(GlobalCache::Fp8, 32769, 512), 64 * MIB);
    assert_eq!(vulkan_scratch(GlobalCache::Fp8, 32768, 512), 32 * MIB);
    assert_eq!(vulkan_scratch(GlobalCache::Fp8, 8193, 512), 16 * MIB);
    assert_eq!(vulkan_scratch(GlobalCache::Fp8, 8192, 16), 4 * MIB);
    assert_eq!(vulkan_scratch(GlobalCache::Native, 8192, 512), 4 * MIB);
    assert_eq!(vulkan_scratch(GlobalCache::Native, 512, 512), 0);
}

#[test]
fn fp8_halves_global_storage_and_reserves_the_padded_conversion_once() {
    assert_eq!(
        cache_size(GlobalCache::Fp8, 1 << 20, 512, 2, Backend::Cuda),
        (512 * MIB, 1024 * MIB, "fp8")
    );
    assert_eq!(
        cache_size(GlobalCache::Fp8, 17, 16, 2, Backend::Cuda),
        (8704, 32768, "fp8")
    );
    assert_eq!(
        cache_size(GlobalCache::Fp8, 17, 16, 2, Backend::Other),
        (8704, 0, "fp8")
    );
    assert_eq!(
        cache_size(GlobalCache::Native, 17, 16, 2, Backend::Cuda),
        (17408, 0, "f16")
    );
}

#[test]
fn metal_caches_take_whole_powers_of_two() {
    let size = |kind, context| cache_size(kind, context, 512, 2, Backend::Metal);
    // 682,000 positions at FP16 are 666 MiB a layer and take 1 GiB, which ran a 24 GiB budget out of memory.
    assert_eq!(size(GlobalCache::Native, 682_000), (1024 * MIB, 0, "f16"));
    assert_eq!(size(GlobalCache::Native, 1 << 19), (512 * MIB, 0, "f16"));
    assert_eq!(size(GlobalCache::Fp8, 719_000), size(GlobalCache::Fp8, 1 << 20));
    // Sealed pages keep their size. The open chunk is a power of two already, the scratch is rounded.
    assert_eq!(
        size(GlobalCache::Int4, 200_000),
        (200_000 * 320 + 512 * 1024, 256 * MIB, "int4")
    );
    assert_eq!(
        cache_size(GlobalCache::Native, 682_000, 512, 2, Backend::Other).0,
        682_000 * 1024
    );
    // The window caches: 2,560 positions, and the drafter's eight heads of them.
    assert_eq!(pooled(1024 * 2560, true), 4 * MIB);
    assert_eq!(pooled(4 * 1024 * 2560, true), 16 * MIB);
}

#[test]
fn placement_reads_mixed_layers_and_expands_only_the_dense_tensors() {
    use candle_core::quantized::{gguf_file, GgmlDType, QTensor};
    let path = std::env::temp_dir().join(format!("moqui-ml-glimmer-plan-{}.gguf", std::process::id()));
    let write = |tensors: &[(&str, &QTensor)]| {
        gguf_file::write(&mut std::fs::File::create(&path).unwrap(), &[], tensors).unwrap();
    };
    let input = candle_core::Tensor::from_vec(vec![0.5f32; 256], (1, 256), &candle_core::Device::Cpu).unwrap();
    let bf16 = QTensor::quantize(&input, GgmlDType::BF16).unwrap();
    let q8 = QTensor::quantize(&input, GgmlDType::Q8_0).unwrap();
    let q4 = QTensor::quantize(&input, GgmlDType::Q4_0).unwrap();
    let names: Vec<_> = (0..LAYERS).map(|n| format!("blk.{n}.attn_q.weight")).collect();
    let mut tensors: Vec<_> = names.iter().map(|name| (name.as_str(), &q8)).collect();
    tensors[1].1 = &q4;
    tensors.extend([("token_embd.weight", &bf16), ("output.weight", &q4)]);
    write(&tensors);

    let discrete = Memory {
        host: false,
        cpu: false,
        repack: false,
    };
    let (gpu, allocation) = measure(&path, Part::Target, discrete).unwrap();
    assert_eq!(gpu[0], 8 * 34);
    assert_eq!(gpu[1], 8 * 18);
    assert_eq!(gpu[51], 8 * (34 + 18));
    assert_eq!(allocation.mapped, 256 * 2);
    let cpu = Sizes::read(&path, None, None, &Device::Cpu);
    assert_eq!(cpu.layers[0], gpu[0] + 256 * 2);
    assert_eq!(cpu.mapped_bytes(false), allocation.bytes + 256 * 2);

    write(&[
        ("selector_predecessor.weight", &q8),
        ("blk.0.attn_conv_proj.weight", &q4),
        ("fc.weight", &q8),
    ]);
    let (_, draft) = measure(&path, Part::Draft, discrete).unwrap();
    assert_eq!(draft.bytes, 256 * 4 + 8 * 34);
    let (_, cpu_draft) = measure(
        &path,
        Part::Draft,
        Memory {
            host: true,
            cpu: true,
            repack: false,
        },
    )
    .unwrap();
    assert_eq!(cpu_draft.bytes, draft.bytes + 256 * 4);
    assert_eq!(cpu_draft.mapped, 8 * 34);
    write(&[("mm.0.weight", &bf16)]);
    let (_, vision) = measure(&path, Part::Vision, discrete).unwrap();
    assert_eq!(vision.bytes, 256 * 4);
    let wrong_body = Sizes::read(&path, None, None, &Device::Cpu);
    std::fs::remove_file(path).unwrap();
    assert!(wrong_body.layers.iter().sum::<u64>() >= 15_686_273_440);
    assert_eq!(wrong_body.mapped_bytes(false), 0);
}

#[test]
fn cuda_and_metal_keep_one_lossless_repack_of_glimmers_iq1_s_and_q2_0() {
    let metal = Memory {
        host: true,
        cpu: false,
        repack: true,
    };
    assert_eq!(metal.resident("projection", 8, 32, 34), Some((34, 0)));
    assert_eq!(metal.resident("token_embd.weight", 30, 32, 0), Some((64, 0)));
    let iq1 = metal.resident("projection", 19, 722_468_864, 141_107_200).unwrap();
    let q2 = metal.resident("projection", 42, 640_679_936, 180_191_232).unwrap();
    assert_eq!(iq1.1 + q2.1, 0);
    assert_eq!(iq1.0 + q2.0 - 141_107_200 - 180_191_232, 197_124_096);
}

#[test]
fn preview_estimates_missing_files_but_skips_nonregular_inputs() {
    let dir = std::env::temp_dir().join(format!("moqui-ml-glimmer-preview-{}", std::process::id()));
    let files = [
        "Muse-Glimmer-absent.gguf".to_string(),
        "dflash-absent.gguf".to_string(),
        "mmproj-absent.gguf".to_string(),
    ];
    let preview = |settings: Value| Sizes::preview(&dir, &files, &settings, &Device::Cpu);
    let fallback = preview(Value::Null).unwrap();
    assert!(fallback.draft.bytes > 0 && fallback.vision.bytes > 0);
    let text = preview(serde_json::json!({"drafts": 0, "vision": false})).unwrap();
    assert_eq!(text.draft.bytes + text.vision.bytes, 0);
    let body = dir.join(&files[0]);
    std::fs::create_dir_all(&body).unwrap();
    assert!(preview(Value::Null).is_none());
    std::fs::remove_dir(body).unwrap();
    std::fs::remove_dir(dir).unwrap();
}
