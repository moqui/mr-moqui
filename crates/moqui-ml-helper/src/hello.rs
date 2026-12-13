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

//! What the helper says of itself in its hello (plans/archive/ML-Helper.md §2.1): its versions, the engine its GPU runs
//! on, what it was built with, the host's memory and the devices it computes on, the CPU first. A GPU is in the list
//! only when this build has its backend and the device opened and ran its probe, so the server's `ml@helper` `auto`
//! takes a GPU helper only where its GPU works; each GPU's name and memory are the hardware report's (nvidia-smi,
//! sysfs, Metal).

use moqui_ml::device::{self, DeviceKind, Engine};
use moqui_ml::hardware::{self, Gpu, GpuVendor, Hardware};
use moqui_ml_proto::message::{DeviceInfo, Hello};
use moqui_ml_proto::types::TensorEngine;

/// The most GPUs of one kind looked for.
const MAX_GPUS: usize = 8;

/// The environment the helper sets for itself first, before a GPU runtime starts: CUDA numbers its GPUs (`cuda:N`) in
/// the PCI bus's order, as nvidia-smi does (the server's detection, this hello's names and memory), not its default
/// fastest first, so `ml@device` `cuda:1` names the same GPU on both sides. The server passes none of its own
/// (moqui-helper's scrubbed environment); `ml@device` is how a GPU is picked.
pub const OWN_ENV: [(&str, &str); 1] = [("CUDA_DEVICE_ORDER", "PCI_BUS_ID")];

/// Sets [`OWN_ENV`]: called first in the helper's `main`, while it has one thread and before CUDA starts.
pub fn set_own_env() {
    for (name, value) in OWN_ENV {
        std::env::set_var(name, value);
    }
}

/// The hello of this helper: the hardware detected and each GPU this build has opened; with `devices`, those (a test's,
/// which opens no GPU and runs no `nvidia-smi`).
pub fn hello(version: &str, devices: Option<Vec<DeviceInfo>>) -> Hello {
    let built = device::built_with();
    let mut hello = Hello::new(version, gpu_engine(&built));
    hello.built_with = built.names().iter().map(|name| (*name).to_string()).collect();
    match devices {
        Some(devices) => {
            hello.memory = hardware::memory();
            hello.devices = devices;
        }
        None => {
            let found = hardware::detect();
            hello.memory = found.memory;
            hello.devices = self::devices(&found);
        }
    }
    hello
}

/// The engine this build's GPU runs on: Burn's in a build with a Burn GPU backend and not candle's CUDA, Metal or
/// Vulkan (a `burn-vulkan` build), else candle's.
fn gpu_engine(built: &device::BuiltWith) -> TensorEngine {
    let burn_gpu = built.burn_cuda || built.burn_vulkan || built.burn_metal;
    if burn_gpu && !built.cuda && !built.metal && !built.candle_vulkan() {
        TensorEngine::Burn
    } else {
        TensorEngine::Candle
    }
}

/// `devices` with the probe against the CPU of a GPU that is not discrete (`integrated`, plans/Candle-Vulkan.md VK4),
/// once the engine weighed it as it started ([`device::probed_gpu_won`]): whether `ml@device` `auto` takes it, said in
/// the status.
pub fn weighed(devices: &mut [DeviceInfo]) {
    for info in devices {
        if let (Some(DeviceKind::Vulkan(ordinal)), Some(true)) = (info.kind.known(), info.integrated) {
            info.beats_cpu = device::probed_gpu_won(ordinal);
        }
    }
}

/// The devices of this build that open, the CPU first.
pub fn devices(found: &Hardware) -> Vec<DeviceInfo> {
    let mut devices = vec![DeviceInfo {
        kind: DeviceKind::Cpu.into(),
        name: found.cpu.model.clone().unwrap_or_else(|| "cpu".to_string()),
        total_bytes: found.memory.total_bytes,
        free_bytes: found.memory.available_bytes,
        bf16: None,
        integrated: None,
        beats_cpu: None,
    }];
    let built = device::built_with();
    let engine = match gpu_engine(&built) {
        TensorEngine::Candle => Engine::Candle,
        TensorEngine::Burn => Engine::Burn,
    };
    let nvidia: Vec<&Gpu> = found
        .gpus
        .iter()
        .filter(|gpu| gpu.vendor == GpuVendor::Nvidia)
        .collect();
    if built.cuda || built.burn_cuda {
        let engine = if built.cuda { Engine::Candle } else { Engine::Burn };
        for ordinal in 0..nvidia.len().clamp(1, MAX_GPUS) {
            if let Some(info) = opened(engine, DeviceKind::Cuda(ordinal), nvidia.get(ordinal).copied()) {
                devices.push(info);
            }
        }
    }
    if built.candle_vulkan() {
        // candle's Vulkan GPUs by its ordinals, but NVIDIA's where CUDA has them (one GPU, one entry); each sized from
        // the hardware report's GPU at the same PCI address (else of the same name), else from what Vulkan says, and
        // named by Vulkan where the report has only sysfs' label
        for gpu in device::vulkan_gpus().into_iter().take(MAX_GPUS) {
            let vendor = match gpu.vendor_id {
                0x10de => GpuVendor::Nvidia,
                0x1002 => GpuVendor::Amd,
                0x8086 => GpuVendor::Intel,
                _ => GpuVendor::Other,
            };
            if vendor == GpuVendor::Nvidia && built.cuda {
                continue;
            }
            let report = vulkan_report(&gpu, vendor, &found.gpus);
            if let Some(info) = opened(Engine::Candle, DeviceKind::Vulkan(gpu.ordinal), Some(&report)) {
                devices.push(info);
            }
        }
    }
    if built.burn_vulkan {
        // the discrete GPUs by ordinal, as Burn's Vulkan numbers them (an integrated one is vulkan:0 where there is none)
        let others: Vec<&Gpu> = found
            .gpus
            .iter()
            .filter(|gpu| !matches!(gpu.vendor, GpuVendor::Apple))
            .collect();
        for ordinal in 0..others.len().clamp(1, MAX_GPUS) {
            match opened(Engine::Burn, DeviceKind::Vulkan(ordinal), others.get(ordinal).copied()) {
                Some(info) => devices.push(info),
                None => break,
            }
        }
    }
    if built.metal || built.burn_metal {
        let apple = found.gpus.iter().find(|gpu| gpu.vendor == GpuVendor::Apple);
        let engine = if built.metal { Engine::Candle } else { engine };
        if let Some(info) = opened(engine, DeviceKind::Metal(0), apple) {
            devices.push(info);
        }
    }
    devices
}

/// What the hardware report says of candle's Vulkan GPU `gpu`: its GPU at the same PCI address, else of the same name
/// (nvidia-smi's names are the driver's), else what Vulkan says (its largest device-local heap); sysfs' label (`AMD GPU
/// (card1)`) replaced by Vulkan's name.
fn vulkan_report(gpu: &device::VulkanGpu, vendor: GpuVendor, found: &[Gpu]) -> Gpu {
    let reported = gpu
        .pci_address
        .as_ref()
        .and_then(|pci| found.iter().find(|f| f.pci.as_ref() == Some(pci)))
        .or_else(|| found.iter().find(|f| f.vendor == vendor && f.name == gpu.name));
    match reported {
        Some(reported) if reported.source == "sysfs" => Gpu {
            name: gpu.name.clone(),
            ..reported.clone()
        },
        Some(reported) => reported.clone(),
        None => Gpu {
            name: gpu.name.clone(),
            vendor,
            total_bytes: Some(gpu.memory).filter(|bytes| *bytes > 0),
            free_bytes: None,
            used: false,
            source: "vulkan".to_string(),
            pci: gpu.pci_address.clone(),
        },
    }
}

/// The device `kind` of `engine` when it opens (and runs its probe), named from the hardware report's `gpu` and sized
/// as admission measures it (plans/archive/ML-Helper.md H-6): candle's CUDA and Metal by their own reading, Burn's GPUs
/// and candle's Vulkan from the report's, which is the base of their estimate from now on
/// (`device::set_reported_memory`).
fn opened(engine: Engine, kind: DeviceKind, gpu: Option<&Gpu>) -> Option<DeviceInfo> {
    match device::device(engine, kind) {
        Ok(device) => {
            let (total, free) = (gpu.and_then(|gpu| gpu.total_bytes), gpu.and_then(|gpu| gpu.free_bytes));
            device::set_reported_memory(&device, total, free);
            let measured = device::gpu_memory(&device);
            Some(DeviceInfo {
                kind: kind.into(),
                name: gpu.map_or_else(|| kind.name(), |gpu| gpu.name.clone()),
                total_bytes: measured.and_then(|m| m.total_bytes).or(total),
                free_bytes: measured.and_then(|m| m.available_bytes).or(free),
                bf16: Some(device.supports_bf16()),
                integrated: Some(device::is_integrated_gpu(&device)),
                beats_cpu: None,
            })
        }
        Err(error) => {
            tracing::info!("{} is not offered: {error}", kind.name());
            None
        }
    }
}

#[cfg(test)]
#[path = "hello_tests.rs"]
mod tests;
