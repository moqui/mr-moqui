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

//! Devices (plans/Machine-Learning.md §2.1.1, Hardware; §2.1.4, `ml@device`): the CPU always, Metal and CUDA when this
//! binary was built with their feature and the device is present, and `auto`, which takes the best one there is. What
//! hardware the machine has beyond what this binary can use is hardware detection's, not this module's.

use std::collections::HashMap;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Mutex, OnceLock, PoisonError};

use crate::tensor::{self, DType, Device, Tensor};

use crate::error::{Error, Result};

/// Which device a caller asks for, as `ml@device` and `ec.ml`'s `{device}` name it.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum DeviceKind {
    Cpu,
    Metal(usize),
    Cuda(usize),
    /// CUDA if built and present, then Metal, then the CPU.
    Auto,
}

impl DeviceKind {
    /// Parses `cpu`, `metal`, `metal:1`, `cuda`, `cuda:1` or `auto`.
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
            "auto" | "" => Ok(DeviceKind::Auto),
            _ => Err(Error::Device(format!(
                "unknown device '{text}': cpu, metal, cuda or auto"
            ))),
        }
    }
}

/// What this binary was built with: the CPU always, and each optional backend.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct BuiltWith {
    pub cpu: bool,
    pub metal: bool,
    pub cuda: bool,
    pub accelerate: bool,
}

impl BuiltWith {
    /// The names of what is built in, in a fixed order (`cpu`, `metal`, `cuda`, `accelerate`).
    pub fn names(&self) -> Vec<&'static str> {
        let all = [
            ("cpu", self.cpu),
            ("metal", self.metal),
            ("cuda", self.cuda),
            ("accelerate", self.accelerate),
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
    }
}

/// The device for `kind`, the same one for every caller in the process. An explicit GPU that was not built in, is not
/// present or cannot run this binary's kernels is an error; `auto` falls back to the CPU without one (said once in the
/// log when this binary has CUDA and its GPU cannot be used).
pub fn device(kind: DeviceKind) -> Result<Device> {
    match kind {
        DeviceKind::Cpu => Ok(Device::Cpu),
        DeviceKind::Metal(ordinal) => metal(ordinal),
        DeviceKind::Cuda(ordinal) => cuda(ordinal),
        DeviceKind::Auto => {
            let built = built_with();
            if built.cuda {
                match cuda(0) {
                    Ok(d) => return Ok(d),
                    Err(e) => {
                        static SAID: AtomicBool = AtomicBool::new(false);
                        if !SAID.swap(true, Ordering::Relaxed) {
                            tracing::warn!("ml@device auto: {e}; the next device is used");
                        }
                    }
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

/// The name of a device as [`DeviceKind::parse`] reads it (`cpu`, `metal:0`, `cuda:1`), so that a name passed back
/// gives the same device. A GPU is named by the ordinal it was opened with: candle's own `gpu_id` for Metal is the
/// device's registry id, not its ordinal.
pub fn device_name(device: &Device) -> String {
    let opened = gpus()
        .iter()
        .find(|(_, opened)| opened.as_ref().is_ok_and(|d| d.same_device(device)))
        .map(|(kind, _)| *kind);
    match (device.as_candle().location(), opened) {
        (candle_core::DeviceLocation::Cpu, _) => "cpu".to_string(),
        (_, Some(DeviceKind::Metal(n))) => format!("metal:{n}"),
        (_, Some(DeviceKind::Cuda(n))) => format!("cuda:{n}"),
        (candle_core::DeviceLocation::Metal { gpu_id }, _) => format!("metal:{gpu_id}"),
        (candle_core::DeviceLocation::Cuda { gpu_id }, _) => format!("cuda:{gpu_id}"),
    }
}

fn kind_name(kind: DeviceKind) -> String {
    match kind {
        DeviceKind::Cpu => "cpu".to_string(),
        DeviceKind::Metal(n) => format!("metal:{n}"),
        DeviceKind::Cuda(n) => format!("cuda:{n}"),
        DeviceKind::Auto => "auto".to_string(),
    }
}

/// The GPU devices opened so far, by kind and ordinal, and why each one that could not be used could not.
fn gpus() -> std::sync::MutexGuard<'static, HashMap<DeviceKind, std::result::Result<Device, String>>> {
    static GPUS: OnceLock<Mutex<HashMap<DeviceKind, std::result::Result<Device, String>>>> = OnceLock::new();
    GPUS.get_or_init(|| Mutex::new(HashMap::new()))
        .lock()
        .unwrap_or_else(PoisonError::into_inner)
}

/// One device per GPU and ordinal for the whole process. candle gives each `Device::new_*` an id of its own, and tensors
/// on two of them do not mix, so every session and the weight cache (keyed by the device's name) must get the same one.
/// candle panics on an ordinal past the devices there are; that is an error here. A device that could not be used is
/// not tried again (opening one and probing it takes a while, and `auto` asks for each session).
fn shared_gpu(kind: DeviceKind, make: impl FnOnce() -> Result<Device>) -> Result<Device> {
    let mut gpus = gpus();
    if let Some(opened) = gpus.get(&kind) {
        return opened.clone().map_err(Error::Device);
    }
    let opened = std::panic::catch_unwind(std::panic::AssertUnwindSafe(make))
        .unwrap_or_else(|_| Err(Error::Device(format!("{} is not a device here", kind_name(kind)))))
        .map_err(|e| match e {
            Error::Device(why) => why,
            other => other.to_string(),
        });
    gpus.insert(kind, opened.clone());
    opened.map_err(Error::Device)
}

fn metal(ordinal: usize) -> Result<Device> {
    if !built_with().metal {
        return Err(Error::Device("this binary was not built with metal".to_string()));
    }
    shared_gpu(DeviceKind::Metal(ordinal), || {
        candle_core::Device::new_metal(ordinal)
            .map(|d| Device::from_candle(&d))
            .map_err(|e| Error::Device(format!("metal:{ordinal} is not available: {e}")))
    })
}

fn cuda(ordinal: usize) -> Result<Device> {
    if !built_with().cuda {
        return Err(Error::Device("this binary was not built with cuda".to_string()));
    }
    shared_gpu(DeviceKind::Cuda(ordinal), || {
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
