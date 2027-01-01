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

//! A Qwen4 model's plan at its settings before it loads (plans/archive/Qwen4-Local.md §6, "Setting up a local model"): the
//! engine's answer to the Built-in page (`ask_place`'s `plan`) and how it chooses the contexts of a load whose settings
//! set none, so the engine shares the loaded model among as many sessions as the script holds contexts. The settings
//! are read as `ml/qwen4.js`'s `load` passes them to `ec.ml.Qwen4` ([`PlacementConfig::of_settings`]), and the plan is
//! [`Qwen4::plan_for`]'s: the devices opened, their free memory read, the body's header read once per file.

use std::collections::HashMap;
use std::path::{Path, PathBuf};
use std::sync::{Mutex, OnceLock, PoisonError};
use std::time::SystemTime;

use moqui_ml_proto::types::PlanReport;
use serde_json::Value;

use super::model::Qwen4;
use super::placement::{KvCache, ModelSizes, PlacementConfig, Plan, VisionSizes};
use crate::error::{Error, Result};

const MIB: u64 = 1024 * 1024;

/// The body's name pattern `ml/qwen4.js` looks for when its settings name none.
const BODY_SUFFIX: &str = "-00001-of-00002.gguf";

/// How the vision tower's file is named, beside the body.
const VISION_PREFIX: &str = "mmproj";

/// A GPU besides `device` for the first layers. CUDA takes the first other GPU that opens.
/// Vulkan uses the same discrete peers as Glimmer and prefers the one with the most free memory.
pub fn second_gpu(device: &str) -> Option<String> {
    automatic_peer(&PlacementConfig {
        device: device.into(),
        ..PlacementConfig::default()
    })
}

fn automatic_peer(config: &PlacementConfig) -> Option<String> {
    use moqui_ml_meta::device::DeviceKind;
    match DeviceKind::parse(&config.device).ok()? {
        DeviceKind::Cuda(primary) => (0..8)
            .filter(|&n| n != primary)
            .map(DeviceKind::Cuda)
            .find(|&kind| crate::device::device(kind).is_ok())
            .map(DeviceKind::name),
        kind @ (DeviceKind::Vulkan(_) | DeviceKind::Auto) => {
            let primary = crate::device::device(kind).ok()?;
            if !primary.is_vulkan() {
                return None;
            }
            let peers = crate::device::other_gpus(&primary);
            config.vulkan_peer(peers.iter().filter_map(|gpu| {
                let free = crate::device::gpu_memory(gpu)?.available_bytes?;
                Some((crate::device::device_name(gpu), free))
            }))
        }
        DeviceKind::Cpu | DeviceKind::Metal(_) => None,
    }
}

impl PlacementConfig {
    /// Compare the same free bytes that the plan will use, preferring the first card on a tie.
    fn vulkan_peer(&self, peers: impl DoubleEndedIterator<Item = (String, u64)>) -> Option<String> {
        peers
            .rev()
            .max_by_key(|(name, free)| self.left_of(name, *free))
            .map(|(name, _)| name)
    }

    /// Preview and load resolve the same option after reading the CPU expert override.
    pub(crate) fn set_second_device(&mut self, setting: Option<&str>) {
        self.choose_second(setting, automatic_peer);
    }

    fn choose_second(&mut self, setting: Option<&str>, find: impl FnOnce(&Self) -> Option<String>) {
        self.auto_vulkan_second = false;
        self.second_device = match setting {
            None | Some("auto") => {
                let peer = find(self);
                if peer.as_deref().is_some_and(|s| s.starts_with("vulkan:")) {
                    self.auto_vulkan_second = self.cpu_expert_layers.is_none();
                    peer.filter(|_| self.auto_vulkan_second)
                } else {
                    peer
                }
            }
            Some("none" | "") => None,
            Some(name) => Some(name.to_string()),
        };
    }

    /// The placement a Qwen4 model's settings (its catalog entry's, with its row's over them) give on `device`, as
    /// `ml/qwen4.js`'s `load` passes them: `max_tokens` the context (8192), `contexts` (none: the plan chooses),
    /// `kv_cache`, `mtp_drafts` above 0 the MTP block (2), `prefill_chunk`, `cpu_expert_layers`, `engram_cache_mb`,
    /// `reserve_mb`, `reserve_others_mb` (what chosen contexts leave each GPU for the other models), `decode_threads` and
    /// `second_device` (`auto`: another CUDA or discrete Vulkan GPU, `none`, or a device name).
    ///
    /// # Errors
    ///
    /// A `kv_cache` that is not one ([`KvCache::parse`]).
    pub fn of_settings(settings: &Value, device: &str) -> Result<PlacementConfig> {
        Self::beside_others(settings, device, &[])
    }

    fn beside_others(settings: &Value, device: &str, others: &[(String, i64)]) -> Result<PlacementConfig> {
        let number = |key: &str| settings.get(key).and_then(Value::as_f64).filter(|n| n.is_finite());
        let whole = |key: &str| number(key).map(|n| n.max(0.0) as u64);
        let mut config = PlacementConfig {
            device: device.to_string(),
            others: others.to_vec(),
            context: whole("max_tokens").map_or(8192, |n| n.max(1) as usize),
            contexts: whole("contexts").map(|n| n.max(1) as usize),
            contexts_least: whole("contexts_least").map_or(1, |n| n as usize),
            mtp: number("mtp_drafts").is_none_or(|n| n > 0.0),
            ..PlacementConfig::default()
        };
        if let Some(name) = settings.get("kv_cache").and_then(Value::as_str) {
            config.kv_cache = KvCache::parse(name)?;
        }
        if let Some(n) = whole("prefill_chunk") {
            config.prefill_chunk = n.max(1) as usize;
        }
        config.cpu_expert_layers = whole("cpu_expert_layers").map(|n| n as usize);
        if let Some(n) = whole("engram_cache_mb") {
            config.engram_cache = n.saturating_mul(MIB);
        }
        if let Some(n) = whole("reserve_mb") {
            config.reserve = n.saturating_mul(MIB);
        }
        if let Some(n) = whole("reserve_others_mb") {
            config.reserve_others = n.saturating_mul(MIB);
        }
        config.cpu_decode_threads = whole("decode_threads").map(|n| n as usize);
        config.set_second_device(settings.get("second_device").and_then(Value::as_str));
        Ok(config.bounded())
    }
}

/// The body among a model's `files` (relative to `dir`): its `body` setting's, else the first shard's.
pub(crate) fn body_of(dir: &Path, files: &[String], settings: &Value) -> Option<PathBuf> {
    let named = settings.get("body").and_then(Value::as_str);
    let found = match named {
        Some(name) => files
            .iter()
            .find(|file| file.as_str() == name || file.ends_with(&format!("/{name}"))),
        None => files.iter().find(|file| file.ends_with(BODY_SUFFIX)),
    };
    found.map(|file| dir.join(file))
}

/// The vision tower's file among a model's `files`, unless its `vision` setting is false: the model then loads without it.
pub(crate) fn vision_of(dir: &Path, files: &[String], settings: &Value) -> Option<PathBuf> {
    if settings.get("vision").and_then(Value::as_bool) == Some(false) {
        return None;
    }
    let named = |file: &&String| {
        let name = file.rsplit('/').next().unwrap_or(file);
        name.starts_with(VISION_PREFIX) && name.ends_with(".gguf")
    };
    files.iter().find(named).map(|file| dir.join(file))
}

/// The sizes of `body`, read once while the file's length and time are those it was read at: a page that shows the
/// plan reads the header (with its tokenizer) at most once per file.
fn sizes_of(body: &Path) -> Result<ModelSizes> {
    type Key = (PathBuf, u64, Option<SystemTime>);
    static READ: OnceLock<Mutex<HashMap<PathBuf, (Key, ModelSizes)>>> = OnceLock::new();
    let meta = std::fs::metadata(body).map_err(|source| Error::Io {
        path: body.to_path_buf(),
        source,
    })?;
    let key: Key = (body.to_path_buf(), meta.len(), meta.modified().ok());
    let read = READ.get_or_init(|| Mutex::new(HashMap::new()));
    if let Some((at, sizes)) = read.lock().unwrap_or_else(PoisonError::into_inner).get(body) {
        if *at == key {
            return Ok(sizes.clone());
        }
    }
    let sizes = ModelSizes::read(body)?;
    read.lock()
        .unwrap_or_else(PoisonError::into_inner)
        .insert(body.to_path_buf(), (key, sizes.clone()));
    Ok(sizes)
}

/// The plan of a Qwen4 model in `dir` with `files` at its `settings` on `device` now ([`Qwen4::plan_for`]), beside
/// `others` ([`PlacementConfig::others`]), and the config it was made at; `None` when no body is among its files (not a Qwen4 model, or its files not named so).
///
/// # Errors
///
/// A setting that does not read, a header that does not, a device that does not open, or a plan that does not fit
/// (with its numbers).
pub fn plan_of(
    dir: &Path,
    files: &[String],
    settings: &Value,
    device: &str,
    others: &[(String, i64)],
) -> Option<Result<(Plan, PlacementConfig)>> {
    let body = body_of(dir, files, settings)?;
    Some((|| {
        let mut config = PlacementConfig::beside_others(settings, device, others)?;
        // a tower that does not read is left out, as the load leaves it
        config.vision = vision_of(dir, files, settings).and_then(|file| VisionSizes::read(&file).ok());
        // the header read once per file; the plan made again each time, against the devices' free memory now
        let plan = Qwen4::plan_with(sizes_of(&body)?, &config)?;
        Ok((plan, config))
    })())
}

/// [`plan_of`] as the helper answers it: the plan's figures, or its refusal with the numbers.
pub fn report_of(
    dir: &Path,
    files: &[String],
    settings: &Value,
    device: &str,
    others: &[(String, i64)],
) -> Option<PlanReport> {
    Some(match plan_of(dir, files, settings, device, others)? {
        Ok((plan, config)) => report(&plan, &config),
        Err(error) => PlanReport {
            device: device.to_string(),
            context: settings
                .get("max_tokens")
                .and_then(Value::as_u64)
                .map_or(8192, |n| n as usize),
            refused: Some(error.to_string()),
            ..PlanReport::default()
        },
    })
}

/// A plan's figures for the page.
pub fn report(plan: &Plan, config: &PlacementConfig) -> PlanReport {
    let gpu = config.device != "cpu";
    let kv_cache = match (config.kv_cache, gpu) {
        (KvCache::Auto, true) | (KvCache::F16, _) => "f16",
        (KvCache::Fp8, _) => "fp8",
        (KvCache::Auto, false) | (KvCache::F32, _) => "f32",
    };
    PlanReport {
        glimmer: None,
        device: config.device.clone(),
        budget: plan.budget,
        fixed: plan.fixed,
        device_experts: plan.device_experts,
        layers: plan.layers,
        device_layers: plan.layers - plan.cpu_expert_layers - plan.second_layers,
        cpu_layers: plan.cpu_expert_layers,
        host_experts: plan.host_experts,
        prompt_copy: plan.prompt_copy,
        second_device: config.second_device.clone().filter(|_| plan.second_layers > 0),
        second_layers: plan.second_layers,
        second_used: plan.second_used,
        second_budget: plan.second_budget,
        context: config.context,
        contexts: plan.contexts,
        contexts_chosen: plan.contexts_chosen,
        cache: plan.cache,
        reserve_others: plan.reserve_others,
        contexts_limit: plan.contexts_limit.map(|limit| limit.text(plan.contexts + 1)),
        device_free: plan.device_free(),
        second_free: plan.second_free().unwrap_or(0),
        kv_cache: kv_cache.to_string(),
        vision: plan.vision_text(),
        text: plan.describe(),
        refused: None,
    }
}

#[cfg(test)]
#[path = "preview_tests.rs"]
mod tests;
