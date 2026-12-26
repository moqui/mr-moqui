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

//! Hardware detection (plans/archive/Machine-Learning.md §2.4, Hardware; §2.1.4, admission): what System's Built-in
//! page shows at its top and what the engine's admission check reads.
//!
//! - The CPU: its model, physical and logical cores, and the SIMD features candle's kernels use (AVX2, AVX-512, NEON
//!   and the rest), by `std::arch`'s runtime detection.
//! - Memory, total and available: the `sysctl` and `vm_stat` commands on macOS, `/proc/meminfo` on Linux and Android
//!   held to a cgroup v2 limit when the process runs under one, `GlobalMemoryStatusEx` on Windows. Other systems report
//!   none (`None`, never zero).
//! - GPUs: the Metal device in a metal build (through candle, which `moqui_ml::hardware::detect` opens and passes
//!   in), Apple's GPU otherwise on Apple silicon, NVIDIA cards by `nvidia-smi` when it is on the `PATH`, and the DRM
//!   cards of `/sys/class/drm` on Linux (AMD's VRAM from amdgpu).
//! - What this binary was built with, and the hints: an NVIDIA card on a build without CUDA would be used by a CUDA
//!   build (or is usable by candle's Vulkan in a vulkan build); an AMD or Intel GPU is used by candle's Vulkan in a
//!   vulkan build (`ml@device` `auto` takes a discrete one, and an integrated one that beat the CPU in its probe).
//!
//! Nothing here fails: a reading the platform does not give is `None` or left out.

// Its parsers are tested on every system; only Linux and Android read the files (Android not the DRM cards').
#[cfg_attr(not(target_os = "linux"), allow(dead_code))]
mod linux;
#[cfg_attr(not(target_os = "macos"), allow(dead_code))]
mod macos;
#[cfg(target_os = "windows")]
mod windows;

use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};
use std::time::{Duration, Instant};

use serde::{Deserialize, Serialize};

use crate::device::BuiltWith;

/// What the machine has, as System's Built-in page shows it.
#[derive(Debug, Clone, Serialize)]
pub struct Hardware {
    /// `macos`, `linux`, `windows`, … (`std::env::consts::OS`).
    pub os: String,
    /// `aarch64`, `x86_64`, … (`std::env::consts::ARCH`).
    pub arch: String,
    pub cpu: Cpu,
    pub memory: Memory,
    pub gpus: Vec<Gpu>,
    /// What this binary was built with: `cpu`, `metal`, `cuda`, `vulkan`, `accelerate`.
    pub built_with: Vec<String>,
    /// Lines for the page: a GPU a build of another kind would use, one the engine never uses.
    pub hints: Vec<String>,
}

#[derive(Debug, Clone, Serialize)]
pub struct Cpu {
    /// As the system names it (`Apple M1 Pro`, `AMD EPYC 7763 64-Core Processor`).
    pub model: Option<String>,
    pub physical_cores: Option<usize>,
    pub logical_cores: usize,
    /// The SIMD features found at run time, in a fixed order (`neon`, `fp16`, `dotprod`, … or `sse4.2`, `avx2`, …).
    pub features: Vec<String>,
}

#[derive(Debug, Clone, Copy, Default, Serialize, Deserialize, PartialEq, Eq)]
pub struct Memory {
    pub total_bytes: Option<u64>,
    /// What a new allocation can have without the system swapping: free and reclaimable memory.
    pub available_bytes: Option<u64>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum GpuVendor {
    Apple,
    Nvidia,
    Amd,
    Intel,
    Other,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Gpu {
    pub name: String,
    pub vendor: GpuVendor,
    /// The card's own memory; on Apple silicon the system's, of which Metal recommends this much as a working set.
    pub total_bytes: Option<u64>,
    pub free_bytes: Option<u64>,
    /// Whether this binary computes on it (a CUDA card on a CUDA build, Metal on a metal build).
    pub used: bool,
    /// Where it was found: `metal`, `system`, `nvidia-smi` or `sysfs`.
    pub source: String,
    /// Its PCI address (`0000:01:00.0`, [`pci_address`]'s form), where it was found with one: nvidia-smi's and sysfs'.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub pci: Option<String>,
}

/// A PCI address in one form, `domain:bus:device.function` in lower-case hexadecimal of 4, 2, 2 and 1 digits, from
/// nvidia-smi's (`00000000:01:00.0`), sysfs' or Vulkan's; `None` for text that is not one.
pub fn pci_address(text: &str) -> Option<String> {
    let mut parts = text.trim().split(':');
    let (domain, bus, slot) = (parts.next()?, parts.next()?, parts.next()?);
    if parts.next().is_some() {
        return None;
    }
    let (device, function) = slot.split_once('.')?;
    let hex = |t: &str| u32::from_str_radix(t, 16).ok();
    Some(format!(
        "{:04x}:{:02x}:{:02x}.{:x}",
        hex(domain)?,
        hex(bus)?,
        hex(device)?,
        hex(function)?
    ))
}

/// Everything, for the page, for a binary built with `built`: `metal` gives the Metal device a metal build opened
/// (`moqui_ml::hardware::detect` passes candle's), `None` elsewhere. Runs `nvidia-smi` when it is on the `PATH` (for
/// at most a few seconds).
pub fn detect_with(built: &BuiltWith, metal: impl FnOnce() -> Option<Gpu>) -> Hardware {
    let built_with: Vec<String> = built.names().iter().map(|name| (*name).to_string()).collect();
    let gpus = gpus(built, metal);
    let hints = hints(&gpus, built);
    Hardware {
        os: std::env::consts::OS.to_string(),
        arch: std::env::consts::ARCH.to_string(),
        cpu: cpu(),
        memory: memory(),
        gpus,
        built_with,
        hints,
    }
}

/// The CPU alone: cheap, no process run.
pub fn cpu() -> Cpu {
    let logical_cores = std::thread::available_parallelism().map_or(1, std::num::NonZeroUsize::get);
    let (model, physical_cores) = cpu_model_and_cores();
    Cpu {
        model,
        physical_cores,
        logical_cores,
        features: simd_features(),
    }
}

/// Total and available memory now: cheap enough for each admission check.
pub fn memory() -> Memory {
    memory_less_mapped(0)
}

/// [`memory`], with `mapped` bytes of file pages the caller holds mapped (a model's weights mapped from their file)
/// taken out: all of them from Linux's `MemAvailable`, which counts them free resident or not, and from a cgroup v2
/// limit's room the part not resident (`linux::with_cgroup`; `memory.current` counts the resident pages already).
/// From macOS's figure (free, inactive and speculative pages) comes out what those may hold of them: all but as many as
/// there are active file pages (`macos::parse_vm_stat`). On Windows no weights are mapped, and nothing comes out.
pub fn memory_less_mapped(mapped: u64) -> Memory {
    #[cfg(target_os = "macos")]
    let memory = macos::memory(mapped);
    #[cfg(any(target_os = "linux", target_os = "android"))]
    let memory = linux::memory(mapped);
    #[cfg(target_os = "windows")]
    let memory = {
        let _ = mapped;
        windows::memory()
    };
    #[cfg(not(any(
        target_os = "macos",
        target_os = "linux",
        target_os = "android",
        target_os = "windows"
    )))]
    let memory = {
        let _ = mapped;
        Memory::default()
    };
    memory
}

fn cpu_model_and_cores() -> (Option<String>, Option<usize>) {
    #[cfg(target_os = "macos")]
    return macos::cpu();
    #[cfg(any(target_os = "linux", target_os = "android"))]
    return linux::cpu();
    #[cfg(not(any(target_os = "macos", target_os = "linux", target_os = "android")))]
    return (None, None);
}

/// The SIMD features candle's CPU kernels (gemm, the k-quant dot products) use, as `std::arch` finds them at run time.
pub fn simd_features() -> Vec<String> {
    let mut found: Vec<&str> = Vec::new();
    #[cfg(target_arch = "x86_64")]
    {
        macro_rules! check {
            ($($name:tt),*) => {
                $(if std::arch::is_x86_feature_detected!($name) { found.push($name); })*
            };
        }
        check!(
            "sse4.2",
            "avx",
            "avx2",
            "fma",
            "f16c",
            "avx512f",
            "avx512bw",
            "avx512vl",
            "avx512vnni",
            "avx512bf16"
        );
    }
    #[cfg(target_arch = "aarch64")]
    {
        macro_rules! check {
            ($($name:tt),*) => {
                $(if std::arch::is_aarch64_feature_detected!($name) { found.push($name); })*
            };
        }
        check!("neon", "fp16", "dotprod", "i8mm", "bf16", "sve", "sve2");
    }
    found.into_iter().map(str::to_string).collect()
}

fn gpus(built: &BuiltWith, metal: impl FnOnce() -> Option<Gpu>) -> Vec<Gpu> {
    let mut gpus = Vec::new();
    apple_gpu(metal, &mut gpus);
    // `used`: a CUDA card in a cuda build. What Vulkan could open depends on ml@device, which the hints say.
    let nvidia = nvidia_smi(built.cuda);
    let have_nvidia = !nvidia.is_empty();
    gpus.extend(nvidia);
    #[cfg(target_os = "linux")]
    for gpu in linux::drm_gpus() {
        // nvidia-smi's rows name the card and its memory; sysfs only its vendor.
        if gpu.vendor == GpuVendor::Nvidia && have_nvidia {
            continue;
        }
        let mut gpu = gpu;
        gpu.used = gpu.vendor == GpuVendor::Nvidia && built.cuda;
        gpus.push(gpu);
    }
    let _ = have_nvidia;
    gpus
}

/// The Metal device a metal build opened (`metal`); on Apple silicon without one, the chip's GPU by its name (Metal
/// names it as the chip), not used. Elsewhere it pushes nothing.
fn apple_gpu(metal: impl FnOnce() -> Option<Gpu>, gpus: &mut Vec<Gpu>) {
    let gpu = metal();
    #[cfg(all(target_os = "macos", target_arch = "aarch64"))]
    let gpu = gpu.or_else(apple_silicon_gpu);
    gpus.extend(gpu);
}

/// Apple silicon's GPU by the chip's name, not used.
#[cfg(all(target_os = "macos", target_arch = "aarch64"))]
fn apple_silicon_gpu() -> Option<Gpu> {
    let (name, _) = cpu_model_and_cores();
    Some(Gpu {
        name: name?,
        vendor: GpuVendor::Apple,
        total_bytes: memory().total_bytes,
        free_bytes: None,
        used: false,
        source: "system".to_string(),
        pci: None,
    })
}

/// `nvidia-smi --query-gpu=name,memory.total,memory.free,pci.bus_id --format=csv,noheader,nounits` when it is on the
/// `PATH`.
fn nvidia_smi(cuda: bool) -> Vec<Gpu> {
    let Some(program) = on_path("nvidia-smi") else {
        return Vec::new();
    };
    let args = [
        "--query-gpu=name,memory.total,memory.free,pci.bus_id",
        "--format=csv,noheader,nounits",
    ];
    let Some(text) = run_for(&program, &args, Duration::from_secs(5)) else {
        return Vec::new();
    };
    parse_nvidia_smi(&text, cuda)
}

/// nvidia-smi's CSV rows (`name, total MiB, free MiB`, and the PCI bus id where asked for).
pub(crate) fn parse_nvidia_smi(text: &str, cuda: bool) -> Vec<Gpu> {
    let mib = |field: Option<&str>| -> Option<u64> {
        let field = field?.trim().trim_end_matches("MiB").trim();
        field.parse::<u64>().ok().and_then(|n| n.checked_mul(1024 * 1024))
    };
    text.lines()
        .filter(|line| !line.trim().is_empty())
        .map(|line| {
            let mut fields = line.split(',');
            let name = fields.next().unwrap_or("").trim().to_string();
            Gpu {
                name,
                vendor: GpuVendor::Nvidia,
                total_bytes: mib(fields.next()),
                free_bytes: mib(fields.next()),
                used: cuda,
                source: "nvidia-smi".to_string(),
                pci: fields.next().and_then(pci_address),
            }
        })
        .collect()
}

/// The legs of live speech (a stream's session and a voice's) a GPU of `total` bytes serves at once by its compute: two
/// per 16 GB, at least one (plans/archive/ML-Helper.md §2.2: two kept up on a 16 GB RTX 5070 Ti; H-7 measures again).
pub fn legs_per_gpu(total: u64) -> usize {
    const EIGHT_GIB: u64 = 8 << 30;
    usize::try_from(total.saturating_add(EIGHT_GIB / 2) / EIGHT_GIB)
        .unwrap_or(usize::MAX)
        .max(1)
}

/// How candle's Vulkan takes a GPU, in the hints (plans/archive/Candle-Vulkan.md VK4).
const CANDLE_VULKAN_HINT: &str =
    "usable by candle's Vulkan (ml@device auto: a discrete GPU, an integrated one that beats the CPU; vulkan:N names one)";

/// The hints of §2.4 for the GPUs found.
pub fn hints(gpus: &[Gpu], built: &BuiltWith) -> Vec<String> {
    let mut hints = Vec::new();
    for gpu in gpus {
        match gpu.vendor {
            GpuVendor::Nvidia if !built.cuda && built.vulkan => {
                hints.push(format!("{}: {CANDLE_VULKAN_HINT}", gpu.name));
            }
            GpuVendor::Amd | GpuVendor::Intel | GpuVendor::Other if built.vulkan => {
                hints.push(format!("{}: {CANDLE_VULKAN_HINT}", gpu.name));
            }
            GpuVendor::Nvidia if !built.cuda => hints.push(format!(
                "{}: this build does not use NVIDIA GPUs; a CUDA build would use it",
                gpu.name
            )),
            GpuVendor::Apple if !built.metal => hints.push(format!(
                "{}: this build computes on the CPU; a metal build would use the GPU",
                gpu.name
            )),
            GpuVendor::Amd | GpuVendor::Intel | GpuVendor::Other => hints.push(format!(
                "{}: not used; the engine computes on NVIDIA (CUDA) and Apple (Metal) GPUs only, and on others through \
                 Vulkan (a vulkan build)",
                gpu.name
            )),
            _ => {}
        }
    }
    hints
}

/// The first `name` in a directory of `PATH`.
fn on_path(name: &str) -> Option<PathBuf> {
    let path = std::env::var_os("PATH")?;
    std::env::split_paths(&path)
        .map(|dir| dir.join(name))
        .find(|candidate| is_executable(candidate))
}

fn is_executable(path: &Path) -> bool {
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        path.metadata()
            .is_ok_and(|meta| meta.is_file() && meta.permissions().mode() & 0o111 != 0)
    }
    #[cfg(not(unix))]
    path.is_file()
}

/// A program's standard output when it exits successfully within `limit`; killed and `None` past it.
fn run_for(program: &Path, args: &[&str], limit: Duration) -> Option<String> {
    let mut child = Command::new(program)
        .args(args)
        .stdin(Stdio::null())
        .stdout(Stdio::piped())
        .stderr(Stdio::null())
        .spawn()
        .ok()?;
    let started = Instant::now();
    loop {
        match child.try_wait() {
            Ok(Some(status)) if status.success() => break,
            Ok(Some(_)) | Err(_) => return None,
            Ok(None) if started.elapsed() >= limit => {
                let _ = child.kill();
                let _ = child.wait();
                return None;
            }
            Ok(None) => std::thread::sleep(Duration::from_millis(20)),
        }
    }
    let mut text = String::new();
    use std::io::Read;
    child.stdout.take()?.read_to_string(&mut text).ok()?;
    Some(text)
}

#[cfg(test)]
#[path = "tests.rs"]
mod tests;
