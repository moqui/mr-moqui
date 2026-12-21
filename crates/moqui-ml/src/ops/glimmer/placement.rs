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

//! Whole-layer placement for the catalog's Muse Glimmer 1.5 30B Q4_K files (GL1/GL3). The same calculation
//! drives the preview and loader. The target alone uses a global cache, the drafter keeps local windows only.

use super::{Config, GlobalCache};
use crate::device::{device, device_name, gpu_memory, DeviceKind};
use crate::error::{Error, Result};
use crate::tensor::Device;
use moqui_ml_proto::types::{GlimmerDevice, PlanReport};
use serde_json::Value;

const MIB: u64 = 1024 * 1024;
const HEAD: u64 = 202048 * 6656 * 144 / 256;
const BODY: u64 = 15_686_273_440;
const DRAFT: u64 = 1_883_980_192;
const SELECTORS: u64 = 2 * 202048 * 256 * 4;
const LAYER: u64 = (BODY - 2 * HEAD) / 52;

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

// Bytes per global layer per slot and temporary bytes per GPU. CUDA tensor-core
// attention converts the live FP8 prefix to FP16, rounded up to a 16-position tile.
fn cache_size(kind: GlobalCache, context: u64, chunk: u64, unit: u64, cuda: bool) -> (u64, u64, &'static str) {
    match kind {
        GlobalCache::Native => (512 * unit * context, 0, if unit == 4 { "f32" } else { "f16" }),
        GlobalCache::Fp8 => (
            512 * context,
            if cuda {
                context.next_multiple_of(16) * 512 * 2
            } else {
                0
            },
            "fp8",
        ),
        GlobalCache::Int4 => (512 * (context * 20 / 32 + unit * chunk), context * 512 * unit, "int4"),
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
    draft: bool,
    vision: bool,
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
    let local = unit * 512 * context.min(2048 + chunk) * contexts;
    let global_cache = match settings.get("kv_cache").and_then(Value::as_str).unwrap_or("auto") {
        "auto" | "f16" => GlobalCache::Native,
        "int4" => GlobalCache::Int4,
        "fp8" if !dev.is_cpu() => GlobalCache::Fp8,
        "fp8" => return Err(Error::invalid("Glimmer", "FP8 cache requires a GPU")),
        other => return Err(Error::invalid("Glimmer", format!("unknown global cache type {other}"))),
    };
    let (global, scratch, cache_name) = cache_size(global_cache, context, chunk, unit, dev.is_cuda());
    let scratch = if dev.is_vulkan() {
        scratch + vulkan_scratch(global_cache, context, chunk)
    } else {
        scratch
    };
    let global = contexts * global;
    let device_size = |device: String, n: u64, full: u64, weights: u64, main: bool| {
        GlimmerDevice {
            device,
            weights,
            window_kv: (n - full) * local,
            global_kv: full * global,
            // BF16 selector tables and conv projections are expanded to f32 on load.
            drafter: if main && draft {
                // The two selector tables stay on the host alongside the sampler.
                DRAFT + 448 * MIB + 5 * local * 4 - if dev.is_cpu() { 0 } else { SELECTORS }
            } else {
                0
            },
            vision: if main && vision { 2 * 1024 * MIB } else { 0 },
            working: 512 * MIB + chunk * 512 * 1024 + scratch,
        }
    };
    let used = |split: u64| {
        device_size(
            name.clone(),
            52 - split,
            13 - split / 4,
            BODY - split * LAYER - if split > 0 { HEAD } else { 0 },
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
            let other_size = |n: u64| device_size(device_name(&second), n, n / 4, HEAD + n * LAYER, false);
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
    if vision {
        report.vision = Some(name.clone())
    }
    if report.fixed > body_budget {
        if vision {
            let (cfg, mut text) = plan(settings, dev, others, draft, false)?;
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
        cache_size(GlobalCache::Fp8, 1 << 20, 512, 2, true),
        (512 * MIB, 1024 * MIB, "fp8")
    );
    assert_eq!(cache_size(GlobalCache::Fp8, 17, 16, 2, true), (8704, 32768, "fp8"));
    assert_eq!(cache_size(GlobalCache::Fp8, 17, 16, 2, false), (8704, 0, "fp8"));
    assert_eq!(cache_size(GlobalCache::Native, 17, 16, 2, true), (17408, 0, "f16"));
}
