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
use candle_core::quantized::GgmlDType;
use moqui_ml_proto::types::PlanReport;
use serde_json::Value;

const MIB: u64 = 1 << 20;
const PAIR_ELEMENTS: u64 = 2 * 512 * 768 * 4096;
const LAYERS: usize = 28;
const EMBED: u64 = 262144 * 3072 / 32 * 34;
const TRUNK: u64 = 5 * 1024 * MIB;
const WORK: u64 = 1024 * MIB;

pub(crate) struct Config {
    pub device: candle_core::Device,
    pub(super) experts: GgmlDType,
    second: Option<candle_core::Device>,
    primary_count: usize,
    secondary_count: usize,
    pub drafts: usize,
    pub context: usize,
    pub chunk: usize,
}
impl Config {
    pub(super) fn has_cpu_experts(&self) -> bool {
        self.primary_count + self.secondary_count < LAYERS
    }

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

pub(super) const RECURRENT: u64 = 32 * (24 * 128 * 64 + 3 * 16896) * 4;
pub(super) const HIDDEN: u64 = 3072 * 4;
const MTP_PROJECTIONS: u64 = 128 * MIB;

pub(super) fn prediction_quant(experts: GgmlDType) -> GgmlDType {
    // Concise IQ1_M retains the original MXFP4 prediction block.
    if experts == GgmlDType::IQ1M {
        GgmlDType::MXFP4
    } else {
        experts
    }
}

fn expert_pair(quant: GgmlDType) -> u64 {
    PAIR_ELEMENTS / quant.block_size() as u64 * quant.type_size() as u64
}

fn cache_bytes(tokens: usize, mtp: bool) -> u64 {
    let attention = (8 + u64::from(mtp)) * (2 * 256 + 128) * 4 * tokens.max(256).next_power_of_two() as u64;
    RECURRENT + attention + if mtp { HIDDEN } else { 0 }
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
pub(crate) fn mapped(plan: &PlanReport, settings: &Value) -> u64 {
    let mtp = settings["mtp_drafts"].as_f64().unwrap_or_default() > 0.;
    let projections = if mtp { 82_318_080 } else { 0 };
    plan.host_experts
        + EMBED
        + if plan.device == "cpu" {
            4_405_303_296 + projections
        } else {
            0
        }
}

pub(crate) fn host_weights(plan: &PlanReport, settings: &Value) -> u64 {
    let mtp = settings["mtp_drafts"].as_f64().unwrap_or_default() > 0.;
    let extra = if mtp { MTP_PROJECTIONS } else { 0 };
    plan.host_experts + EMBED + if plan.device == "cpu" { TRUNK + extra } else { 0 }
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
    // The optional prediction layer can use a different quantization. Only
    // the 28 routed pairs in the text trunk participate in this plan.
    let (quant, experts) = match settings.get("expert_quant") {
        None => ("MXFP4", GgmlDType::MXFP4),
        Some(Value::String(s)) if s == "MXFP4" => ("MXFP4", GgmlDType::MXFP4),
        Some(Value::String(s)) if s == "IQ1_M" => ("IQ1_M", GgmlDType::IQ1M),
        Some(Value::String(s)) if s == "Q3_K" => ("Q3_K", GgmlDType::Q3K),
        _ => return Err(Error::invalid(super::OP, "expert_quant must be MXFP4, IQ1_M or Q3_K")),
    };
    let pair = expert_pair(experts);
    let draft_pair = expert_pair(prediction_quant(experts));
    let context = number("max_tokens", 65536, 1, 1048576)? as usize;
    let chunk = number("prefill_chunk", 512, 1, 512)? as usize;
    number("contexts", 1, 1, 1)?;
    let reserve = number("reserve_mb", 512, 0, 1048576)? * MIB;
    let parked = number("parked_mb", 2048, 0, 1048576)? * MIB;
    let name = device_name(dev);
    let first = budget(dev, others, reserve)?;
    let drafts = number("mtp_drafts", 0, 0, 3)? as usize;
    let cache = cache_bytes(context, drafts > 0);
    // Place block 40 on the primary GPU with the shared head. On CPU
    // its expert matrices are mapped just like the other routed layers.
    let mtp = if drafts > 0 {
        MTP_PROJECTIONS + if dev.is_vulkan() { draft_pair } else { 0 }
    } else {
        0
    };
    let fixed = TRUNK + WORK + cache + parked + mtp;
    let primary_count = if dev.is_vulkan() {
        (first.saturating_sub(fixed) / pair).min(LAYERS as u64) as usize
    } else {
        0
    };
    let mut report = PlanReport {
        device: name.clone(),
        budget: first,
        fixed,
        device_layers: primary_count,
        device_experts: pair * primary_count as u64,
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
            (report.second_budget.saturating_sub(WORK) / pair).min((LAYERS - primary_count) as u64) as usize;
        if report.second_layers > 0 {
            report.second_used = report.second_layers as u64 * pair + WORK;
            second = d.as_candle().cloned();
        }
        report.second_free = report.second_budget - report.second_used;
    }
    report.cpu_layers = LAYERS - primary_count - report.second_layers;
    report.host_experts = report.cpu_layers as u64 * pair;
    if drafts > 0 && !dev.is_vulkan() {
        report.host_experts += draft_pair;
    }
    report.text=format!("NemoChonk trunk on {name}, {context} tokens, {quant} expert layers on primary GPU {primary_count}, second GPU {}, CPU {}",report.second_layers,report.cpu_layers);
    if drafts > 0 {
        report.text.push_str(&format!(", MTP on {name} ({drafts} drafts)"));
    }
    Ok((
        Config {
            drafts,
            device: dev.as_candle().cloned().unwrap_or(candle_core::Device::Cpu),
            second,
            experts,
            primary_count,
            secondary_count: report.second_layers,
            context,
            chunk,
        },
        report,
    ))
}
