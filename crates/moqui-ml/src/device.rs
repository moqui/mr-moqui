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
//! feature and the device is present: on candle Metal and CUDA, on Burn CUDA and Vulkan (the CPU there is Flex); and
//! `auto`, which takes the best one there is. What hardware the machine has beyond what this binary can use is hardware
//! detection's, not this module's.

use std::collections::HashMap;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Mutex, OnceLock, PoisonError};

pub use crate::tensor::Engine;
use crate::tensor::{self, DType, Device, Tensor};

use crate::error::{Error, Result};

/// Which device a caller asks for, as `ml@device` and `ec.ml`'s `{device}` name it.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum DeviceKind {
    Cpu,
    Metal(usize),
    Cuda(usize),
    /// A Vulkan GPU (Burn's), by its index among the discrete GPUs.
    Vulkan(usize),
    /// The best device the engine has: on candle CUDA if built and present, then Metal, then the CPU; on Burn CUDA,
    /// then Vulkan's discrete GPU, then Flex.
    Auto,
}

impl DeviceKind {
    /// Parses `cpu`, `metal`, `metal:1`, `cuda`, `cuda:1`, `vulkan`, `vulkan:1` or `auto`.
    pub fn parse(text: &str) -> Result<Self> {
        let text = text.trim();
        let (name, ordinal) = match text.split_once(':') {
            Some((name, n)) => {
                let Ok(n) = n.parse::<usize>() else {
                    return Err(Error::Device(format!("bad device ordinal in '{text}'")));
                };
                (name, n)
            }
            None => (text, 0),
        };
        match name.to_ascii_lowercase().as_str() {
            "cpu" => Ok(DeviceKind::Cpu),
            "metal" | "mps" => Ok(DeviceKind::Metal(ordinal)),
            "cuda" | "gpu" => Ok(DeviceKind::Cuda(ordinal)),
            "vulkan" => Ok(DeviceKind::Vulkan(ordinal)),
            "auto" | "" => Ok(DeviceKind::Auto),
            _ => Err(Error::Device(format!(
                "unknown device '{text}': cpu, metal, cuda, vulkan or auto"
            ))),
        }
    }
}

/// What this binary was built with: the CPU always, and each optional backend of each engine.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct BuiltWith {
    pub cpu: bool,
    pub metal: bool,
    pub cuda: bool,
    pub accelerate: bool,
    /// Burn, on Flex.
    pub burn: bool,
    pub burn_cuda: bool,
    pub burn_vulkan: bool,
    pub burn_metal: bool,
}

impl BuiltWith {
    /// The names of what is built in, in a fixed order (`cpu`, `metal`, `cuda`, `accelerate`, `burn`, `burn-cuda`,
    /// `burn-vulkan`, `burn-metal`).
    pub fn names(&self) -> Vec<&'static str> {
        let all = [
            ("cpu", self.cpu),
            ("metal", self.metal),
            ("cuda", self.cuda),
            ("accelerate", self.accelerate),
            ("burn", self.burn),
            ("burn-cuda", self.burn_cuda),
            ("burn-vulkan", self.burn_vulkan),
            ("burn-metal", self.burn_metal),
        ];
        all.iter().filter(|(_, on)| *on).map(|(name, _)| *name).collect()
    }
}

/// What this binary was built with.
pub fn built_with() -> BuiltWith {
    BuiltWith {
        cpu: true,
        metal: cfg!(feature = "metal"),
        cuda: cfg!(feature = "cuda"),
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

fn candle_device(kind: DeviceKind) -> Result<Device> {
    match kind {
        DeviceKind::Cpu => Ok(Device::Cpu),
        DeviceKind::Metal(ordinal) => metal(ordinal),
        DeviceKind::Cuda(ordinal) => cuda(ordinal),
        DeviceKind::Vulkan(_) => Err(Error::Device(
            "vulkan is a device of the burn engine (ml@engine burn), not of candle's".to_string(),
        )),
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
/// never a workspace's `target/` (CubeCL's default) nor the user's cache. Set it before a Burn GPU opens (opening one
/// compiles its probe's kernels): the caller that opens the device does (moqui-llm's engine), and `session::Engine::new`
/// again, which changes nothing when it is already there. The setting is the process's (CubeCL's environment is one);
/// it takes the place of a `cubecl.toml`'s `[environment] path`. Each change makes CubeCL drop what it holds in
/// memory (and on CUDA keep its loaded modules), so it is made only when the directory differs. A directory that
/// cannot be made is logged and CubeCL keeps its default; in a build without a Burn GPU backend it does nothing.
pub fn set_kernel_cache(dir: &std::path::Path) {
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
    match kind {
        DeviceKind::Cpu => "cpu".to_string(),
        DeviceKind::Metal(n) => format!("metal:{n}"),
        DeviceKind::Cuda(n) => format!("cuda:{n}"),
        DeviceKind::Vulkan(n) => format!("vulkan:{n}"),
        DeviceKind::Auto => "auto".to_string(),
    }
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

#[cfg(test)]
#[path = "device_tests.rs"]
mod tests;
