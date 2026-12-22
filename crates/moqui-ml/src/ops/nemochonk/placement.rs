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

//! Reserve the trunk and cache on the main device. Place whole expert
//! pairs on Vulkan, keeping remaining layers memory mapped on the CPU.
use crate::device::{device, device_name, gpu_memory, DeviceKind};
use crate::error::{Error, Result};
use crate::tensor::Device;
use moqui_ml_proto::types::PlanReport;
use serde_json::Value;

const MIB: u64 = 1 << 20;
const PAIR: u64 = 2 * 512 * 768 * 4096 / 32 * 17;
const LAYERS: usize = 28;
const EMBED: u64 = 262144 * 3072 / 32 * 34;
const TRUNK: u64 = 5 * 1024 * MIB;
const WORK: u64 = 1024 * MIB;

pub(crate) struct Config {
    pub device: candle_core::Device,
    second: Option<candle_core::Device>,
    primary_count: usize,
    secondary_count: usize,
    pub context: usize,
    pub chunk: usize,
}
impl Config {
    pub fn expert_device(&self, index: usize) -> &candle_core::Device {
        if index < self.primary_count {
            &self.device
        } else if index < self.primary_count + self.secondary_count {
            self.second.as_ref().unwrap_or(&candle_core::Device::Cpu)
        } else {
            &candle_core::Device::Cpu
        }
    }
}

pub(super) fn cache_bytes(tokens: usize) -> u64 {
    let recurrent = 32 * (24 * 128 * 64 + 3 * 16896) * 4;
    let attention = 8 * (2 * 256 + 128) * 4 * tokens.max(256).next_power_of_two() as u64;
    recurrent + attention
}

fn budget(dev: &Device, others: &[(String, i64)], reserve: u64) -> Result<u64> {
    if dev.is_cpu() {
        return Ok(0);
    }
    let name = device_name(dev);
    let available = gpu_memory(dev)
        .and_then(|m| m.available_bytes)
        .ok_or_else(|| Error::Device(format!("no memory reading for {name}")))?;
    let taken = others
        .iter()
        .filter(|(d, _)| d == &name)
        .fold(0i64, |s, (_, v)| s.saturating_add(*v));
    Ok(available
        .saturating_add_signed(taken.saturating_neg())
        .saturating_sub(reserve))
}

/// Sum of Q8_0 blocks in the 40 target layers and output head.
/// The F32 router and the norms use ordinary storage.
pub(crate) fn mapped(plan: &PlanReport) -> u64 {
    plan.host_experts + EMBED + if plan.device == "cpu" { 4_405_303_296 } else { 0 }
}

pub(crate) fn host_weights(plan: &PlanReport) -> u64 {
    plan.host_experts + EMBED + if plan.device == "cpu" { TRUNK } else { 0 }
}

pub(crate) fn plan(settings: &Value, dev: &Device, others: &[(String, i64)]) -> Result<(Config, PlanReport)> {
    let number = |key: &str, default: u64, min: u64, max: u64| -> Result<u64> {
        let Some(value) = settings.get(key) else {
            return Ok(default);
        };
        match value.as_f64() {
            Some(v) if v.fract() == 0. && v >= min as f64 && v <= max as f64 => Ok(v as u64),
            _ => Err(Error::invalid(
                super::OP,
                format!("{key} must be an integer in {min}..={max}"),
            )),
        }
    };
    let context = number("max_tokens", 65536, 1, 1048576)? as usize;
    let chunk = number("prefill_chunk", 512, 1, 512)? as usize;
    number("contexts", 1, 1, 1)?;
    let reserve = number("reserve_mb", 512, 0, 1048576)? * MIB;
    let parked = number("parked_mb", 2048, 0, 1048576)? * MIB;
    let name = device_name(dev);
    let first = budget(dev, others, reserve)?;
    let cache = cache_bytes(context);
    let fixed = TRUNK + WORK + cache + parked;
    let primary_count = if dev.is_vulkan() {
        (first.saturating_sub(fixed) / PAIR).min(LAYERS as u64) as usize
    } else {
        0
    };
    let mut report = PlanReport {
        device: name.clone(),
        budget: first,
        fixed,
        device_layers: primary_count,
        device_experts: PAIR * primary_count as u64,
        layers: LAYERS,
        context,
        contexts: 1,
        cache,
        kv_cache: "f32".into(),
        ..Default::default()
    };
    if !dev.is_cpu() && fixed > first {
        report.refused = Some(format!(
            "{name} needs {} MiB for the NemoChonk trunk and caches, {} MiB available",
            fixed / MIB,
            first / MIB
        ))
    }
    report.device_free = first.saturating_sub(fixed + report.device_experts);
    let mut second = None;
    if let Some(on) = settings
        .get("second_device")
        .and_then(Value::as_str)
        .filter(|s| !matches!(*s, "none" | ""))
    {
        let d = device(DeviceKind::parse(on)?)?;
        if !dev.is_vulkan() || !d.is_vulkan() || device_name(&d) == name {
            return Err(Error::invalid(
                super::OP,
                "a second device requires two different Vulkan GPUs",
            ));
        }
        report.second_device = Some(device_name(&d));
        report.second_budget = budget(&d, others, reserve)?;
        report.second_layers =
            (report.second_budget.saturating_sub(WORK) / PAIR).min((LAYERS - primary_count) as u64) as usize;
        if report.second_layers > 0 {
            report.second_used = report.second_layers as u64 * PAIR + WORK;
            second = d.as_candle().cloned();
        }
        report.second_free = report.second_budget - report.second_used;
    }
    report.cpu_layers = LAYERS - primary_count - report.second_layers;
    report.host_experts = report.cpu_layers as u64 * PAIR;
    report.text=format!("NemoChonk trunk on {name}, {context} tokens, MXFP4 expert layers on primary GPU {primary_count}, second GPU {}, CPU {}",report.second_layers,report.cpu_layers);
    Ok((
        Config {
            device: dev.as_candle().cloned().unwrap_or(candle_core::Device::Cpu),
            second,
            primary_count,
            secondary_count: report.second_layers,
            context,
            chunk,
        },
        report,
    ))
}
