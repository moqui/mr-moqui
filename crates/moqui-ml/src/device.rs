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

//! Devices (plans/archive/Machine-Learning.md §2.1.1, Hardware; §2.1.4, `ml@device`; plans/ML-Burn-Engine.md §2,
//! `ml@engine`): of the engine `ml@engine` names, the CPU always, and each GPU when this binary was built with its
//! feature and the device is present: on candle Metal, CUDA and Vulkan (plans/Candle-Vulkan.md), on Burn CUDA and
//! Vulkan (the CPU there is Flex); and `auto`, which takes the best one there is: on candle CUDA, then Metal, then a
//! discrete Vulkan GPU, then one that is not discrete (integrated, virtual or other) that won its probe against the CPU
//! ([`probe`], plans/Candle-Vulkan.md VK4), then the CPU. What hardware the machine has beyond what this binary can use is hardware detection's, not this
//! module's.

use std::collections::HashMap;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Mutex, OnceLock, PoisonError};

pub use crate::tensor::Engine;
use crate::tensor::{self, DType, Device, Tensor};

use crate::error::{Error, Result};

/// The device names and the build flags are moqui-ml-meta's, which has no candle (plans/archive/ML-Helper.md §2.1).
pub use moqui_ml_meta::device::{BuiltWith, DeviceError, DeviceKind};

/// What this binary was built with.
pub fn built_with() -> BuiltWith {
    BuiltWith {
        cpu: true,
        metal: cfg!(feature = "metal"),
        cuda: cfg!(feature = "cuda"),
        vulkan: cfg!(feature = "vulkan"),
        accelerate: cfg!(feature = "accelerate"),
        burn: cfg!(feature = "burn"),
        burn_cuda: cfg!(feature = "burn-cuda"),
        burn_vulkan: cfg!(feature = "burn-vulkan"),
        burn_metal: cfg!(feature = "burn-metal"),
    }
}

/// The device of `engine` for `kind`, the same one for every caller in the process. An engine or a GPU that was not
/// built in, is not present or cannot run this binary's kernels is an error; `auto` falls back to the CPU without one
/// (said once in the log when this binary has a GPU backend whose GPU cannot be used).
pub fn device(engine: Engine, kind: DeviceKind) -> Result<Device> {
    match engine {
        Engine::Candle => candle_device(kind),
        Engine::Burn => burn_device(kind),
    }
}

/// The device a session on `kind` opens (plans/archive/ML-Helper.md H7): of `asked` when its model names an engine (a
/// row's
/// `burn-cpu`); of `engine` alone unless `per_device` (`ml@engine` `candle` or `burn`); else (`auto`) of the engine its
/// device needs (`moqui_ml_proto::types::session_engine`): the CPU on candle's, where q8_0's quantizing loads are,
/// whatever this binary's other backends; a GPU on the engine this binary runs it on, `engine`'s first where both do;
/// `auto` the best GPU of either engine (`engine`'s first), else candle's CPU.
pub fn session_device(engine: Engine, per_device: bool, asked: Option<Engine>, kind: DeviceKind) -> Result<Device> {
    if let Some(asked) = asked {
        return device(asked, kind);
    }
    if !per_device {
        return device(engine, kind);
    }
    if kind == DeviceKind::Auto {
        let other = match engine {
            Engine::Candle => Engine::Burn,
            Engine::Burn => Engine::Candle,
        };
        let gpu = [engine, other]
            .into_iter()
            .find_map(|engine| device(engine, DeviceKind::Auto).ok().filter(|d| !d.is_cpu()));
        return Ok(gpu.unwrap_or(Device::Cpu));
    }
    let on = moqui_ml_proto::types::session_engine(engine.into(), true, None, kind, &built_with());
    device(on.into(), kind)
}

/// Whether `device` is an integrated GPU (Vulkan tells, candle's and Burn's; the others are taken as not). On candle's
/// Vulkan every GPU that is not a discrete one counts (an integrated, virtual or other one): `auto` probes each such
/// GPU against the CPU before it takes it, and the hello says so.
pub fn is_integrated_gpu(device: &Device) -> bool {
    #[cfg(feature = "burn")]
    if let Device::Burn(burn) = device {
        return burn.is_integrated_gpu();
    }
    #[cfg(feature = "vulkan")]
    if let Some(candle_core::Device::Vulkan(vulkan)) = device.as_candle() {
        return vulkan.info().device_type != candle_core::vulkan::VulkanDeviceType::DiscreteGpu;
    }
    let _ = device;
    false
}

/// A GPU candle's Vulkan can open, as [`vulkan_gpus`] lists it.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct VulkanGpu {
    /// Its ordinal, `vulkan:N`: discrete GPUs first, then integrated ones, each in the driver's order.
    pub ordinal: usize,
    pub name: String,
    /// The PCI vendor id (0x10de NVIDIA, 0x1002 AMD, 0x8086 Intel).
    pub vendor_id: u32,
    pub device_id: u32,
    /// A discrete GPU, which `auto` takes with no probe.
    pub discrete: bool,
    /// An integrated GPU, as the driver says; with a virtual or other GPU, one `auto` probes first (not `discrete`).
    pub integrated: bool,
    /// Its largest device-local memory heap, in bytes.
    pub memory: u64,
    /// Its PCI address (`0000:01:00.0`), where the driver reports it.
    pub pci_address: Option<String>,
    /// The driver as candle's Vulkan says it ([`driver_of`]): its name and the Vulkan version it reports.
    pub driver: String,
}

/// The driver of a GPU as a probe's record keys it: the driver's name, its own version (its version number, and its
/// description such as Mesa's release where it gives one) and the Vulkan version the device reports, so a driver update
/// measures again.
#[cfg(feature = "vulkan")]
fn driver_of(device: &candle_core::vulkan::VulkanDeviceInfo) -> String {
    let (major, minor, patch) = device.api_version;
    let info = if device.driver_info.is_empty() {
        String::new()
    } else {
        format!(" ({})", device.driver_info)
    };
    format!(
        "{} {:#x}{info}, Vulkan {major}.{minor}.{patch}",
        device.driver, device.driver_version
    )
}

/// The GPUs candle's Vulkan numbers, software devices (lavapipe) left out; none without the vulkan feature or a Vulkan
/// loader. Listed once in the process (`auto` asks at each session).
pub fn vulkan_gpus() -> Vec<VulkanGpu> {
    #[cfg(feature = "vulkan")]
    {
        use candle_core::vulkan::VulkanDeviceType;
        static LISTED: OnceLock<Vec<VulkanGpu>> = OnceLock::new();
        LISTED
            .get_or_init(|| {
                candle_core::vulkan::list_devices()
                    .unwrap_or_default()
                    .into_iter()
                    .filter(|d| d.device_type != VulkanDeviceType::Cpu)
                    .map(|d| VulkanGpu {
                        ordinal: d.ordinal,
                        discrete: d.device_type == VulkanDeviceType::DiscreteGpu,
                        integrated: d.is_integrated(),
                        driver: driver_of(&d),
                        name: d.name,
                        vendor_id: d.vendor_id,
                        device_id: d.device_id,
                        memory: d.memory,
                        pci_address: d.pci_address,
                    })
                    .collect()
            })
            .clone()
    }
    #[cfg(not(feature = "vulkan"))]
    Vec::new()
}

/// The Vulkan GPU `auto` takes of `gpus` (as [`vulkan_gpus`] lists them): the first discrete one, else the first one
/// that is not (integrated, virtual or other) when `won` says it won its probe against the CPU; none else.
pub fn auto_vulkan(gpus: &[VulkanGpu], won: impl Fn(&VulkanGpu) -> bool) -> Option<usize> {
    gpus.iter()
        .find(|gpu| gpu.discrete)
        .or_else(|| gpus.iter().find(|gpu| !gpu.discrete).filter(|gpu| won(gpu)))
        .map(|gpu| gpu.ordinal)
}

/// Whether `auto` meets a GPU that is not discrete with nothing better: what this binary has of CUDA and Metal GPUs
/// (`cuda`, `metal`: one opened), and the Vulkan GPUs there are. That GPU's ordinal, which its probe weighs, when it
/// does.
pub fn probed_alone(cuda: bool, metal: bool, gpus: &[VulkanGpu]) -> Option<usize> {
    if cuda || metal || gpus.iter().any(|gpu| gpu.discrete) {
        return None;
    }
    gpus.first().map(|gpu| gpu.ordinal)
}

/// The probe weighed in this process ([`weigh_probed_gpu`]): the GPU's ordinal and whether it won.
fn weighed() -> std::sync::MutexGuard<'static, Option<(usize, bool)>> {
    static WEIGHED: Mutex<Option<(usize, bool)>> = Mutex::new(None);
    WEIGHED.lock().unwrap_or_else(PoisonError::into_inner)
}

/// Whether candle's Vulkan GPU `ordinal`, one that is not discrete, won its probe against the CPU in this process (so
/// `auto` takes it): `None` when it was not weighed (a discrete GPU, a GPU of a CUDA or Metal machine, no probe run
/// yet).
pub fn probed_gpu_won(ordinal: usize) -> Option<bool> {
    weighed().and_then(|(weighed, won)| (weighed == ordinal).then_some(won))
}

/// The source revision of the build the probe's record keys a probe by (the helper's `MOQUI_BUILD_REVISION`, as its
/// hello says it): set by the program before the engine starts; `unknown` when not.
pub fn set_build_revision(revision: &str) {
    let _ = BUILD_REVISION.set(revision.to_string());
}

static BUILD_REVISION: OnceLock<String> = OnceLock::new();

/// Weighs a GPU that is not discrete for `auto` (plans/Candle-Vulkan.md VK4): when candle's Vulkan is this build's and
/// its GPUs are none discrete (no CUDA or Metal GPU opens, no discrete Vulkan GPU is there), the first one's probe
/// against the CPU, remembered in `dir`'s record (the kernel cache) or measured now (well under a second on each),
/// says whether `auto` takes it. Once a process; the engine calls it as it starts with `ml@device` `auto`, after the
/// compute pool is sized. Nothing in a build without candle's Vulkan.
pub fn weigh_probed_gpu(dir: &std::path::Path) {
    #[cfg(feature = "vulkan")]
    {
        static WEIGHED_ONCE: std::sync::Once = std::sync::Once::new();
        WEIGHED_ONCE.call_once(|| {
            let built = built_with();
            if !built.candle_vulkan() {
                return;
            }
            let gpus = vulkan_gpus();
            let cuda = built.cuda && cuda(0).is_ok();
            let metal = built.metal && metal(0).is_ok();
            let Some(ordinal) = probed_alone(cuda, metal, &gpus) else {
                return;
            };
            let Some(gpu) = gpus.into_iter().find(|gpu| gpu.ordinal == ordinal) else {
                return;
            };
            let key = probe::ProbeKey {
                gpu: gpu.name.clone(),
                vendor_id: gpu.vendor_id,
                device_id: gpu.device_id,
                driver: gpu.driver.clone(),
                cpu: crate::hardware::cpu().model.unwrap_or_default(),
                threads: rayon::current_num_threads(),
                revision: BUILD_REVISION.get().map_or("unknown", String::as_str).to_string(),
                probe: probe::PROBE_VERSION,
            };
            let measured = probe::verdict(dir, &key, || {
                let on_gpu = vulkan(ordinal).map_err(|e| e.to_string())?;
                let gpu_device = on_gpu.as_candle().ok_or("not candle's device")?.clone();
                let gpu_time = probe::benchmark(&gpu_device).map_err(|e| e.to_string())?;
                let cpu_time = probe::benchmark(&candle_core::Device::Cpu).map_err(|e| e.to_string())?;
                Ok((gpu_time, cpu_time))
            });
            let took = |ms: Option<f64>| ms.map_or_else(|| "no time".to_string(), |ms| format!("{ms:.1} ms"));
            tracing::info!(
                "ml@device auto: the GPU vulkan:{ordinal} ({}, not a discrete one) took {} for its probe, the CPU {}: \
                 auto takes the {} (kept in {}, which deleting measures again; ml@device vulkan:{ordinal} or cpu \
                 names one outright)",
                gpu.name,
                took(measured.gpu_ms),
                took(measured.cpu_ms),
                if measured.gpu_wins { "GPU" } else { "CPU" },
                dir.join(probe::PROBE_RECORD).display()
            );
            *weighed() = Some((ordinal, measured.gpu_wins));
        });
    }
    #[cfg(not(feature = "vulkan"))]
    let _ = dir;
}

fn candle_device(kind: DeviceKind) -> Result<Device> {
    match kind {
        DeviceKind::Cpu => Ok(Device::Cpu),
        DeviceKind::Metal(ordinal) => metal(ordinal),
        DeviceKind::Cuda(ordinal) => cuda(ordinal),
        DeviceKind::Vulkan(ordinal) => vulkan(ordinal),
        DeviceKind::Auto => {
            let built = built_with();
            if built.cuda {
                match cuda(0) {
                    Ok(d) => return Ok(d),
                    Err(e) => said_once(&e),
                }
            }
            if built.metal {
                if let Ok(d) = metal(0) {
                    return Ok(d);
                }
            }
            if built.candle_vulkan() {
                let won = |gpu: &VulkanGpu| probed_gpu_won(gpu.ordinal) == Some(true);
                if let Some(ordinal) = auto_vulkan(&vulkan_gpus(), won) {
                    match vulkan(ordinal) {
                        Ok(d) => return Ok(d),
                        Err(e) => said_once(&e),
                    }
                }
            }
            Ok(Device::Cpu)
        }
    }
}

/// Logs once in the process why `auto` passed a GPU over.
fn said_once(e: &Error) {
    static SAID: AtomicBool = AtomicBool::new(false);
    if !SAID.swap(true, Ordering::Relaxed) {
        tracing::warn!("ml@device auto: {e}; the next device is used");
    }
}

#[cfg(not(feature = "burn"))]
fn burn_device(_kind: DeviceKind) -> Result<Device> {
    Err(Error::Device(
        "this binary was not built with burn (ml@engine burn needs the burn feature)".to_string(),
    ))
}

#[cfg(feature = "burn")]
fn burn_device(kind: DeviceKind) -> Result<Device> {
    match kind {
        DeviceKind::Cpu => Ok(Device::Burn(tensor::burn_arm::BurnDevice::flex())),
        DeviceKind::Cuda(ordinal) => burn_gpu::cuda(ordinal),
        DeviceKind::Vulkan(ordinal) => burn_gpu::vulkan(ordinal),
        DeviceKind::Metal(ordinal) => burn_gpu::metal(ordinal),
        DeviceKind::Auto => {
            let built = built_with();
            if built.burn_cuda {
                match burn_gpu::cuda(0) {
                    Ok(d) => return Ok(d),
                    Err(e) => said_once(&e),
                }
            }
            if built.burn_vulkan {
                match burn_gpu::vulkan(0) {
                    // an integrated GPU can be slower than the CPU (and short of memory): asked for by name alone
                    Ok(Device::Burn(d)) if d.is_integrated_gpu() => {
                        static SAID: AtomicBool = AtomicBool::new(false);
                        if !SAID.swap(true, Ordering::Relaxed) {
                            tracing::info!(
                                "ml@device auto: the one Vulkan GPU is integrated, which can be slower than the CPU: \
                                 the CPU is used (ml@device vulkan takes the GPU)"
                            );
                        }
                    }
                    Ok(d) => return Ok(d),
                    Err(e) => said_once(&e),
                }
            }
            if built.burn_metal {
                match burn_gpu::metal(0) {
                    Ok(d) => return Ok(d),
                    Err(e) => said_once(&e),
                }
            }
            Ok(Device::Burn(tensor::burn_arm::BurnDevice::flex()))
        }
    }
}

/// Burn's GPUs, each opened once and probed as candle's are.
#[cfg(feature = "burn")]
mod burn_gpu {
    use super::{Error, Result};
    use crate::tensor::Device;

    #[cfg(feature = "burn-cuda")]
    pub(super) fn cuda(ordinal: usize) -> Result<Device> {
        super::shared_gpu(super::Engine::Burn, super::DeviceKind::Cuda(ordinal), || {
            let device = Device::Burn(crate::tensor::burn_arm::BurnDevice::new(burn::tensor::Device::cuda(
                ordinal,
            )));
            super::probe(&device).map_err(|e| Error::Device(format!("cuda:{ordinal} is not available: {e}")))?;
            Ok(device)
        })
    }

    #[cfg(not(feature = "burn-cuda"))]
    pub(super) fn cuda(_ordinal: usize) -> Result<Device> {
        Err(Error::Device("this binary was not built with burn-cuda".to_string()))
    }

    /// The discrete GPU `ordinal` through Vulkan; where there is none, `vulkan:0` is the first integrated GPU (most of
    /// Intel's, AMD's APUs), the machine's one GPU.
    #[cfg(feature = "burn-vulkan")]
    pub(super) fn vulkan(ordinal: usize) -> Result<Device> {
        super::shared_gpu(super::Engine::Burn, super::DeviceKind::Vulkan(ordinal), || {
            // wgpu panics for a GPU kind the machine has none of: caught here, so the integrated one is tried next
            let open = |kind| -> std::result::Result<Device, String> {
                std::panic::catch_unwind(|| {
                    let device = Device::Burn(crate::tensor::burn_arm::BurnDevice::new(burn::tensor::Device::vulkan(
                        kind,
                    )));
                    super::probe(&device).map(|()| device).map_err(|e| e.to_string())
                })
                .unwrap_or_else(|_| Err("not a device here".to_string()))
            };
            match open(burn::tensor::DeviceKind::DiscreteGpu(ordinal)) {
                Ok(device) => Ok(device),
                Err(discrete) if ordinal == 0 => match open(burn::tensor::DeviceKind::IntegratedGpu(0)) {
                    Ok(device) => {
                        tracing::info!("vulkan:0 names the integrated GPU, as there is no discrete one ({discrete})");
                        Ok(device)
                    }
                    Err(e) => Err(Error::Device(format!(
                        "vulkan:0 is not available: no discrete GPU ({discrete}) and no integrated one ({e})"
                    ))),
                },
                Err(e) => Err(Error::Device(format!("vulkan:{ordinal} is not available: {e}"))),
            }
        })
    }

    #[cfg(not(feature = "burn-vulkan"))]
    pub(super) fn vulkan(_ordinal: usize) -> Result<Device> {
        Err(Error::Device("this binary was not built with burn-vulkan".to_string()))
    }

    /// Metal through wgpu with its MSL compiler: one GPU, `metal:0`, wgpu's default (high performance) adapter, the one
    /// GPU of Apple silicon. Burn panics when the device has no native MSL (an Apple7 family or newer and an MSL 3.2
    /// compiler); `shared_gpu` makes that an error. wgpu numbers a Mac's adapters by kind, not as candle's Metal does,
    /// so `metal:1` is refused rather than naming another GPU than candle's `metal:1`.
    #[cfg(feature = "burn-metal")]
    pub(super) fn metal(ordinal: usize) -> Result<Device> {
        if ordinal > 0 {
            return Err(Error::Device(format!(
                "metal:{ordinal}: Burn's Metal opens one GPU, metal:0 (the default one)"
            )));
        }
        super::shared_gpu(super::Engine::Burn, super::DeviceKind::Metal(ordinal), || {
            let kind = burn::tensor::DeviceKind::DefaultDevice;
            let device = Device::Burn(crate::tensor::burn_arm::BurnDevice::new(burn::tensor::Device::metal(
                kind,
            )));
            super::probe(&device).map_err(|e| Error::Device(format!("metal:{ordinal} is not available: {e}")))?;
            Ok(device)
        })
    }

    #[cfg(not(feature = "burn-metal"))]
    pub(super) fn metal(_ordinal: usize) -> Result<Device> {
        Err(Error::Device("this binary was not built with burn-metal".to_string()))
    }
}

/// Where Burn's GPU backends keep what CubeCL compiles and autotunes, so a model's kernels are built once per machine
/// and not again at each start (plans/ML-Burn-Engine.md §2, Kernel cache): `dir`, the models location's `.kernels`,
/// never a workspace's `target/` (CubeCL's default) nor the user's cache. candle's Vulkan keeps its driver's pipeline
/// cache there too ([`CANDLE_VULKAN_PIPELINE_CACHE`]), loaded into a device already open (the helper's hello opens its
/// GPUs before it is told where the models are) and written at its sync points and by [`save_kernel_caches`]. Set it
/// before a Burn GPU opens (opening one compiles its probe's kernels): the caller that opens the device does
/// (moqui-llm's engine), and `session::Engine::new` again, which changes nothing when it is already there. The setting
/// is the process's (CubeCL's environment is one); it takes the place of a `cubecl.toml`'s `[environment] path`. Each
/// change makes CubeCL drop what it holds in memory (and on CUDA keep its loaded modules), so it is made only when the
/// directory differs. A directory that cannot be made is logged and CubeCL keeps its default; in a build without a GPU
/// backend that caches on disk it does nothing.
pub fn set_kernel_cache(dir: &std::path::Path) {
    #[cfg(feature = "vulkan")]
    match std::fs::create_dir_all(dir) {
        Ok(()) => candle_core::vulkan::set_pipeline_cache_path(Some(dir.join(CANDLE_VULKAN_PIPELINE_CACHE))),
        Err(e) => tracing::warn!(
            "the kernel cache {}: {e}; candle's Vulkan keeps no pipeline cache",
            dir.display()
        ),
    }
    #[cfg(any(feature = "burn-cuda", feature = "burn-vulkan", feature = "burn-metal"))]
    {
        if let Err(e) = std::fs::create_dir_all(dir) {
            tracing::warn!("the kernel cache {}: {e}; CubeCL's default is used", dir.display());
            return;
        }
        // CubeCL's runtime configuration (a cubecl.toml, else its defaults) loads once, at the first device, and
        // sets its own root then: loaded first here, so the root set after it is the one that stays
        use burn::cubecl::config::{CubeClRuntimeConfig, RuntimeConfig};
        let _ = CubeClRuntimeConfig::get();
        if burn::cubecl::environment::root() != dir {
            burn::cubecl::environment::set_root(dir);
        }
    }
    #[cfg(not(any(feature = "burn-cuda", feature = "burn-vulkan", feature = "burn-metal")))]
    let _ = dir;
}

/// The file of candle's Vulkan pipeline cache in the kernel cache (device N past the first adds `.N`).
pub const CANDLE_VULKAN_PIPELINE_CACHE: &str = "candle-vulkan-pipelines.bin";

/// Writes what the GPU backends cache on disk and hold only in memory until then: candle's Vulkan pipeline caches (a
/// pipeline built after the last sync point is otherwise lost). For the engine's shutdown; a failure is logged.
pub fn save_kernel_caches() {
    #[cfg(feature = "vulkan")]
    if let Err(e) = candle_core::vulkan::save_pipeline_caches() {
        tracing::warn!("candle's Vulkan pipeline cache was not written: {e}");
    }
}

/// What a GPU has free now and in all, for admission (plans/archive/ML-Helper.md H-6): candle's CUDA by its driver
/// (`cuMemGetInfo`, for the whole device, other processes' use included); candle's Metal by its working set
/// (`recommendedMaxWorkingSetSize` less what the device has allocated; compiled only on macOS); candle's Vulkan by its
/// memory budget where the device reports one (`VK_EXT_memory_budget`: the budget less the process's use); Burn's GPUs
/// and candle's Vulkan without a budget, whose runtimes say nothing of the device's free memory, an estimate: what the
/// system reported free when the helper looked ([`set_reported_memory`]: nvidia-smi or amdgpu's sysfs, before it
/// confined itself) less what their pools (CubeCL's, candle's suballocator) reserve now beyond what they did then.
/// `None` for a CPU, or what cannot be read.
pub fn gpu_memory(device: &Device) -> Option<crate::hardware::Memory> {
    if device.is_cpu() {
        return None;
    }
    // Vulkan's own budget, where the device reports one (VK_EXT_memory_budget): what the process may still allocate.
    #[cfg(feature = "vulkan")]
    if let Some(candle_core::Device::Vulkan(vulkan)) = device.as_candle() {
        if let Some(free) = vulkan.memory_available() {
            return Some(crate::hardware::Memory {
                total_bytes: Some(vulkan.info().memory),
                available_bytes: Some(free),
            });
        }
    }
    #[cfg(any(feature = "burn", feature = "vulkan"))]
    if let Some(reserved) = pool_reserved(device) {
        let name = device_name(device);
        let reported = reported().get(&name).copied();
        let Some(reported) = reported.filter(|reported| reported.free.is_some()) else {
            unknown_once(&name);
            return reported.map(|reported| crate::hardware::Memory {
                total_bytes: reported.total,
                available_bytes: None,
            });
        };
        let free = reported
            .free
            .map(|free| free.saturating_sub(reserved.saturating_sub(reported.reserved)));
        return Some(crate::hardware::Memory {
            total_bytes: reported.total,
            available_bytes: free,
        });
    }
    candle_gpu_memory(device.as_candle()?)
}

#[cfg(feature = "cuda")]
fn cuda_memory(cuda: &candle_core::CudaDevice) -> Option<crate::hardware::Memory> {
    let (free, total) = cuda.cuda_stream().context().mem_get_info().ok()?;
    Some(crate::hardware::Memory {
        total_bytes: Some(total as u64),
        available_bytes: Some(free as u64),
    })
}

#[cfg_attr(
    not(any(feature = "cuda", all(feature = "metal", target_vendor = "apple"))),
    allow(unused_variables)
)]
fn candle_gpu_memory(device: &candle_core::Device) -> Option<crate::hardware::Memory> {
    #[cfg(feature = "cuda")]
    if let candle_core::Device::Cuda(cuda) = device {
        return cuda_memory(cuda);
    }
    #[cfg(all(feature = "metal", target_vendor = "apple"))]
    if let candle_core::Device::Metal(metal) = device {
        let raw = metal.metal_device();
        let total = raw.recommended_max_working_set_size() as u64;
        let allocated = raw.current_allocated_size() as u64;
        return Some(crate::hardware::Memory {
            total_bytes: Some(total),
            available_bytes: Some(total.saturating_sub(allocated)),
        });
    }
    None
}

/// What the pool of a GPU whose free memory [`gpu_memory`] estimates reserves now: Burn's GPUs (CubeCL's pools) and
/// candle's Vulkan (its suballocator); `None` for the others.
#[cfg(any(feature = "burn", feature = "vulkan"))]
fn pool_reserved(device: &Device) -> Option<u64> {
    #[cfg(feature = "burn")]
    if let Device::Burn(burn) = device {
        if burn.is_cpu() {
            return None;
        }
        return Some(
            burn.as_burn()
                .memory_pool_usage()
                .map_or(0, |usage| usage.bytes_reserved),
        );
    }
    #[cfg(feature = "vulkan")]
    if let Some(candle_core::Device::Vulkan(vulkan)) = device.as_candle() {
        return Some(vulkan.reserved_bytes());
    }
    let _ = device;
    None
}

/// What the system said of a GPU's memory, and what its pool reserved then.
#[derive(Debug, Clone, Copy)]
#[cfg(any(feature = "burn", feature = "vulkan"))]
struct Reported {
    total: Option<u64>,
    free: Option<u64>,
    reserved: u64,
}

/// Logs once per GPU that its free memory is not known, so admission does not check it.
#[cfg(any(feature = "burn", feature = "vulkan"))]
fn unknown_once(name: &str) {
    static SAID: OnceLock<Mutex<std::collections::HashSet<String>>> = OnceLock::new();
    let said = SAID.get_or_init(|| Mutex::new(std::collections::HashSet::new()));
    if said
        .lock()
        .unwrap_or_else(PoisonError::into_inner)
        .insert(name.to_string())
    {
        tracing::warn!(
            "the free memory of {name} is not known (the system reported none when the ML helper started): a load on \
             it is not checked against its memory, and one that does not fit fails in the driver"
        );
    }
}

#[cfg(any(feature = "burn", feature = "vulkan"))]
fn reported() -> std::sync::MutexGuard<'static, HashMap<String, Reported>> {
    static REPORTED: OnceLock<Mutex<HashMap<String, Reported>>> = OnceLock::new();
    REPORTED
        .get_or_init(|| Mutex::new(HashMap::new()))
        .lock()
        .unwrap_or_else(PoisonError::into_inner)
}

/// The memory the system reports for `device` (nvidia-smi, amdgpu's sysfs), the base of [`gpu_memory`]'s estimate on
/// Burn's GPUs and candle's Vulkan; nothing for the others, which measure their own. The helper says it when it opens
/// its GPUs, before it confines itself (it cannot run nvidia-smi after).
pub fn set_reported_memory(device: &Device, total: Option<u64>, free: Option<u64>) {
    #[cfg(any(feature = "burn", feature = "vulkan"))]
    if let Some(reserved) = pool_reserved(device) {
        reported().insert(device_name(device), Reported { total, free, reserved });
    }
    #[cfg(not(any(feature = "burn", feature = "vulkan")))]
    let _ = (device, total, free);
}

/// The name of a device as [`DeviceKind::parse`] reads it (`cpu`, `metal:0`, `cuda:1`, `vulkan:0`), so that a name
/// passed back gives the same device of the same engine. A GPU is named by the ordinal it was opened with: candle's own
/// `gpu_id` for Metal is the device's registry id, not its ordinal.
pub fn device_name(device: &Device) -> String {
    if device.is_cpu() {
        return "cpu".to_string();
    }
    let engine = device.engine();
    let opened = gpus()
        .iter()
        .find(|((e, _), opened)| *e == engine && opened.as_ref().is_ok_and(|d| d.same_device(device)))
        .map(|((_, kind), _)| *kind);
    if let Some(kind) = opened {
        return kind_name(kind);
    }
    match device.as_candle().map(candle_core::Device::location) {
        Some(candle_core::DeviceLocation::Metal { gpu_id }) => format!("metal:{gpu_id}"),
        Some(candle_core::DeviceLocation::Cuda { gpu_id }) => format!("cuda:{gpu_id}"),
        Some(candle_core::DeviceLocation::Vulkan { gpu_id }) => format!("vulkan:{gpu_id}"),
        Some(candle_core::DeviceLocation::Cpu) => "cpu".to_string(),
        None if device.is_cuda() => "cuda:0".to_string(),
        None if device.is_vulkan() => "vulkan:0".to_string(),
        None if device.is_metal() => "metal:0".to_string(),
        None => format!("{engine}"),
    }
}

/// What tells a device's loads apart in the weight cache: its name on candle (`cpu`, `cuda:0`, as before a second
/// engine), its engine and name on Burn (`burn cpu`, `burn cuda:0`), so candle's CPU and Flex, or candle's CUDA and
/// Burn's, never share a load.
pub fn device_key(device: &Device) -> String {
    match device.engine() {
        Engine::Candle => device_name(device),
        engine => format!("{engine} {}", device_name(device)),
    }
}

fn kind_name(kind: DeviceKind) -> String {
    kind.name()
}

/// The GPU devices opened so far, by engine, kind and ordinal, and why each one that could not be used could not.
type Opened = HashMap<(Engine, DeviceKind), std::result::Result<Device, String>>;

fn gpus() -> std::sync::MutexGuard<'static, Opened> {
    static GPUS: OnceLock<Mutex<Opened>> = OnceLock::new();
    GPUS.get_or_init(|| Mutex::new(HashMap::new()))
        .lock()
        .unwrap_or_else(PoisonError::into_inner)
}

/// One device per engine, GPU and ordinal for the whole process. candle gives each `Device::new_*` an id of its own,
/// and tensors on two of them do not mix, so every session and the weight cache (keyed by the device's name) must get
/// the same one. candle panics on an ordinal past the devices there are, and Burn on a device it cannot open; that is
/// an error here. A device that could not be used is not tried again (opening one and probing it takes a while, and
/// `auto` asks for each session).
fn shared_gpu<F: FnOnce() -> Result<Device>>(engine: Engine, kind: DeviceKind, make: F) -> Result<Device> {
    let mut gpus = gpus();
    if let Some(opened) = gpus.get(&(engine, kind)) {
        return opened.clone().map_err(Error::Device);
    }
    let opened = std::panic::catch_unwind(std::panic::AssertUnwindSafe(make))
        .unwrap_or_else(|_| Err(Error::Device(format!("{} is not a device here", kind_name(kind)))))
        .map_err(|e| match e {
            Error::Device(why) => why,
            other => other.to_string(),
        });
    gpus.insert((engine, kind), opened.clone());
    opened.map_err(Error::Device)
}

fn metal(ordinal: usize) -> Result<Device> {
    if !built_with().metal {
        return Err(Error::Device("this binary was not built with metal".to_string()));
    }
    shared_gpu(Engine::Candle, DeviceKind::Metal(ordinal), || {
        candle_core::Device::new_metal(ordinal)
            .map(|d| Device::from_candle(&d))
            .map_err(|e| Error::Device(format!("metal:{ordinal} is not available: {e}")))
    })
}

fn vulkan(ordinal: usize) -> Result<Device> {
    let built = built_with();
    if !built.vulkan {
        return Err(Error::Device(
            "this binary was not built with candle's vulkan (ml@engine burn takes Burn's, in a burn-vulkan build)"
                .to_string(),
        ));
    }
    if !built.candle_vulkan() {
        // its hello lists Burn's Vulkan GPUs, numbered as Burn numbers them (BuiltWith::candle_vulkan)
        return Err(Error::Device(
            "in a build with burn-vulkan, vulkan is Burn's (ml@engine burn); candle's Vulkan is for a build without it"
                .to_string(),
        ));
    }
    shared_gpu(Engine::Candle, DeviceKind::Vulkan(ordinal), || {
        let device = candle_core::Device::new_vulkan(ordinal)
            .map(|d| Device::from_candle(&d))
            .map_err(|e| Error::Device(format!("vulkan:{ordinal} is not available: {e}")))?;
        probe(&device).map_err(|e| Error::Device(format!("vulkan:{ordinal} cannot run this binary's kernels: {e}")))?;
        Ok(device)
    })
}

fn cuda(ordinal: usize) -> Result<Device> {
    if !built_with().cuda {
        return Err(Error::Device("this binary was not built with cuda".to_string()));
    }
    shared_gpu(Engine::Candle, DeviceKind::Cuda(ordinal), || {
        let device = candle_core::Device::new_cuda(ordinal)
            .map(|d| Device::from_candle(&d))
            .map_err(|e| Error::Device(format!("cuda:{ordinal} is not available: {e}")))?;
        // a device that opens may still refuse the kernels this binary carries: say so here, not at a model's load
        probe(&device).map_err(|e| Error::Device(cuda_refused(ordinal, &e.to_string())))?;
        Ok(device)
    })
}

/// One small computation on `device`: its kernels load and run.
fn probe(device: &Device) -> tensor::Result<()> {
    Tensor::ones(4, DType::F32, device)?
        .affine(2.0, 1.0)?
        .to_vec1::<f32>()
        .map(|_| ())
}

/// Why `cuda:<ordinal>` cannot be used when its probe failed with `error`. candle's kernels are PTX the driver compiles
/// when they load; a driver older than the toolkit that wrote them refuses them (`CUDA_ERROR_UNSUPPORTED_PTX_VERSION`).
fn cuda_refused(ordinal: usize, error: &str) -> String {
    let hint = if error.contains("PTX") {
        ". The CUDA toolkit this binary was built with is newer than the driver supports (nvidia-smi shows the \
         driver's CUDA Version): build it with a toolkit no newer than that, or update the driver"
    } else {
        ""
    };
    format!("cuda:{ordinal} cannot run this binary's kernels: {error}{hint}")
}

#[path = "device_probe.rs"]
pub mod probe;

#[cfg(test)]
#[path = "device_tests.rs"]
mod tests;
