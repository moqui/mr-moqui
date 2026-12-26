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

//! The helper's limits on itself (plans/archive/ML-Helper.md §2.1, "The helper is confined";
//! docs/interfaces/Ml-Helper.md, The boundary), each through a safe API and each logged, never fatal, when the system
//! does not have it (as moqui-gpl-helper's media helper does). How is `moqui_helper::confine`'s, and what is reached is
//! here.
//!
//! - **No core dump** ([`no_core_dumps`]): a crash does not write the weights or a caller's text to disk (every Unix), and
//!   on Linux the process is not dumpable, so no core goes to a program the system names (`core_pattern` with a `|`)
//!   either and no other process of the user reads its memory.
//! - **Landlock** ([`confine`], Linux): once, after the configure and before the first session, the process is held to
//!   what [`reach`] lists: every thread of it on a kernel with Landlock's ABI 8, and on one before it the thread that
//!   confines and those it starts from then on, not the threads a GPU driver started at the hello (said in the log and
//!   in the status, [`how_held`]). Held to: reading (never executing) the models (the store, `ml@model-roots` and
//!   each catalog model's own files location, which the server sends resolved), the components' script libraries
//!   and model scripts, its own executable file, the system's libraries (`/usr`, `/lib*`), the dynamic linker's and the
//!   GPU drivers' few files under `/etc`, its own `/proc/self` and the few system tables a CPU or GPU stack reads in
//!   `/proc` and `/sys`; writing only its kernel cache and its spill directory; the GPU device files and `/dev/null`,
//!   `/dev/zero`, `/dev/full` and the random devices. Nothing else: not the directory of its executable (in a deploy
//!   that is the runtime, with `.env`, `conf/`, `db/`), not the rest of `/etc`, `/opt` or `/home`, not another
//!   process's `/proc` (another's `environ`). No TCP, no abstract Unix socket or signal outside itself, and on a kernel
//!   with Landlock's ABI 9 no pathname Unix socket either. Landlock only tightens and cannot be lifted, so a configure
//!   is taken once. A GPU's device files and driver state are opened at the hello, before it; a driver's own cache
//!   under the home directory (CUDA's `~/.nv/ComputeCache`) is not reached: its kernels are kept in the kernel cache.
//! - **No new socket** ([`no_new_sockets`], Linux on x86_64, aarch64 and riscv64): a seccomp filter answers `socket`
//!   (and `io_uring_setup`, whose operations a filter cannot see) with an error, so the helper cannot reach a pathname
//!   Unix socket, such as a local database's, which Landlock before its ABI 9 does not cover, nor send UDP. The sockets
//!   a GPU driver made at the hello stay usable.
//! - **Serving** ([`confine_serving`], the serve mode, plans/archive/Candle-Vulkan.md §6 RH2): the same, with the offered
//!   models' scripts, directories and libraries read too. Its listener was bound before, and accepting on it needs no
//!   right to bind, so no TCP port is granted: it binds and connects nowhere (Landlock's ABI 4), and accepting makes
//!   no new socket, so seccomp holds as in the stdin mode. A kernel before ABI 4 has no TCP rules: the seccomp filter
//!   alone keeps it from opening a socket to connect or bind with.

use std::path::{Path, PathBuf};

use moqui_helper::confine::{existing, PLAIN_DEVICES};
pub use moqui_helper::confine::{no_core_dumps, no_new_sockets, Reach};
use moqui_ml_meta::device::BuiltWith;
use moqui_ml_proto::message::{Configure, CUDA_KERNELS};

/// The system's libraries, read (dlopen'd when a model first needs them: cuBLAS, a Vulkan driver), never executed.
const LIBRARIES: &[&str] = &["/usr", "/lib", "/lib64", "/lib32"];

/// The system's own files a CPU or GPU stack reads after the hello, each read only: the dynamic linker's configuration,
/// the local time, the GPU drivers' and Vulkan's configuration; the process's own `/proc` entry (`/proc/self` names
/// the helper's own when the rule is made) and the kernel's tables of CPUs, memory, devices and drivers; the devices,
/// buses, classes and modules in `/sys` and the control groups (a memory or CPU limit).
const SYSTEM: &[&str] = &[
    "/etc/ld.so.cache",
    "/etc/ld.so.conf",
    "/etc/ld.so.conf.d",
    "/etc/ld.so.preload",
    "/etc/localtime",
    "/etc/nvidia",
    "/etc/vulkan",
    "/etc/glvnd",
    "/etc/OpenCL",
    "/etc/drirc",
    "/proc/self",
    "/proc/cpuinfo",
    "/proc/meminfo",
    "/proc/stat",
    "/proc/devices",
    "/proc/driver",
    "/proc/sys/vm/mmap_min_addr",
    "/proc/sys/vm/overcommit_memory",
    "/sys/devices",
    "/sys/bus",
    "/sys/class",
    "/sys/dev",
    "/sys/module",
    "/sys/fs/cgroup",
];

/// The GPU device files a driver opens: DRM's render and card nodes (Vulkan) and AMD's compute node; with every entry
/// of `/dev` named `nvidia*` (each GPU, the control, UVM and capability nodes).
const GPU_DEVICES: &[&str] = &["/dev/dri", "/dev/kfd"];

/// What `configure` lets the helper reach, for the executable `exe` (its own file, never its directory), each path
/// that exists (the kernel cache and the spill directory made first).
pub fn reach(configure: &Configure, exe: Option<&Path>) -> Reach {
    reach_built(configure, exe, &moqui_ml::device::built_with())
}

/// [`reach`] for a helper built with `built`.
fn reach_built(configure: &Configure, exe: Option<&Path>, built: &BuiltWith) -> Reach {
    let engine = &configure.engine;
    let mut data: Vec<PathBuf> = vec![engine.models_location.clone()];
    data.extend(engine.model_roots.iter().cloned());
    // each as the server resolved it, and only while it still resolves to itself (a link swapped in since is not
    // followed to wherever it points now)
    data.extend(
        configure
            .files_locations
            .iter()
            .filter(|location| location.canonicalize().is_ok_and(|real| real == **location))
            .cloned(),
    );
    data.extend(configure.lib_roots.iter().cloned());
    data.extend(configure.script_roots.iter().cloned());
    data.extend(exe.map(Path::to_path_buf));
    let system: Vec<PathBuf> = LIBRARIES.iter().chain(SYSTEM).map(PathBuf::from).collect();
    let mut write = Vec::new();
    // the kernel cache is candle's Vulkan pipelines' and its integrated GPU's probe's: made and written only in a
    // helper built with Vulkan; one with CUDA writes its driver's own directory there alone
    let kernel_cache = configure.kernel_cache.as_ref().and_then(|cache| {
        if built.vulkan {
            Some(cache.clone())
        } else {
            built.cuda.then(|| cache.join(CUDA_KERNELS))
        }
    });
    for dir in [kernel_cache, configure.spill.clone()].into_iter().flatten() {
        if let Err(error) = std::fs::create_dir_all(&dir) {
            tracing::warn!("{} was not made: {error}", dir.display());
        }
        write.push(dir);
    }
    let mut devices: Vec<PathBuf> = PLAIN_DEVICES.iter().chain(GPU_DEVICES).map(PathBuf::from).collect();
    devices.extend(nvidia_devices());
    Reach {
        data: existing(data),
        system: existing(system),
        write: existing(write),
        devices: existing(devices),
    }
}

/// The entries of `/dev` named `nvidia*`: each GPU, `nvidiactl`, `nvidia-uvm`, `nvidia-modeset`, `nvidia-caps`.
fn nvidia_devices() -> Vec<PathBuf> {
    let Ok(entries) = std::fs::read_dir("/dev") else {
        return Vec::new();
    };
    let mut found: Vec<PathBuf> = entries
        .flatten()
        .filter(|entry| entry.file_name().to_string_lossy().starts_with("nvidia"))
        .map(|entry| entry.path())
        .collect();
    found.sort();
    found
}

/// Holds the process to what [`reach`] lists for `configure` (see the module notes). Whether it is enforced, and how, for
/// the log and the status.
pub fn confine(configure: &Configure) -> Result<(bool, &'static str), String> {
    confine_serving(configure, &[])
}

/// [`confine`] for the serve mode: `read` (the offered models' scripts, directories and libraries) read too (see the
/// module notes).
pub fn confine_serving(configure: &Configure, read: &[PathBuf]) -> Result<(bool, &'static str), String> {
    let exe = std::env::current_exe().ok();
    let mut reach = reach(configure, exe.as_deref());
    reach.data = existing(reach.data.into_iter().chain(read.iter().cloned()).collect());
    moqui_helper::confine::confine(&reach)
}

#[cfg(test)]
#[path = "sandbox_tests.rs"]
mod tests;
