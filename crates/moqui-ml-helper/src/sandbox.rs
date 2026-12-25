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
//! does not have it (as moqui-gpl-helper's media helper does).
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

/// The device files every process may use, read and written.
const PLAIN_DEVICES: &[&str] = &["/dev/null", "/dev/zero", "/dev/full", "/dev/urandom", "/dev/random"];

/// The GPU device files a driver opens: DRM's render and card nodes (Vulkan) and AMD's compute node; with every entry
/// of `/dev` named `nvidia*` (each GPU, the control, UVM and capability nodes).
const GPU_DEVICES: &[&str] = &["/dev/dri", "/dev/kfd"];

/// What the helper may reach once confined, each path that exists (see the module notes).
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Reach {
    /// Read (files and listings), never executed: the models, the scripts and their libraries, its own executable.
    pub data: Vec<PathBuf>,
    /// Read, never executed: the system's libraries and the files of [`SYSTEM`].
    pub system: Vec<PathBuf>,
    /// Read and written (made, removed, renamed), never executed: the kernel cache and the spill directory.
    pub write: Vec<PathBuf>,
    /// Read, written and given ioctls: the GPU device files and the plain devices.
    pub devices: Vec<PathBuf>,
}

/// No core dump, its hard limit kept, and on Linux not dumpable, as the server. Whether it was set, for the log.
pub fn no_core_dumps() -> Result<(), String> {
    #[cfg(unix)]
    {
        use rustix::process::{getrlimit, setrlimit, Resource, Rlimit};
        let held = getrlimit(Resource::Core);
        setrlimit(
            Resource::Core,
            Rlimit {
                current: Some(0),
                maximum: held.maximum,
            },
        )
        .map_err(|error| format!("RLIMIT_CORE=0: {error}"))?;
    }
    #[cfg(target_os = "linux")]
    {
        use rustix::process::{set_dumpable_behavior, DumpableBehavior};
        set_dumpable_behavior(DumpableBehavior::NotDumpable).map_err(|error| format!("PR_SET_DUMPABLE=0: {error}"))?;
    }
    Ok(())
}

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

/// The paths that exist, each once.
fn existing(paths: Vec<PathBuf>) -> Vec<PathBuf> {
    let mut kept: Vec<PathBuf> = Vec::new();
    for path in paths {
        if path.exists() && !kept.contains(&path) {
            kept.push(path);
        }
    }
    kept
}

/// Holds the process to what [`reach`] lists for `configure` (see the module notes). Whether it is enforced, and how, for
/// the log and the status.
#[cfg(target_os = "linux")]
pub fn confine(configure: &Configure) -> Result<(bool, &'static str), String> {
    confine_to(configure, &[])
}

/// [`confine`] for the serve mode: `read` (the offered models' scripts, directories and libraries) read too (see the
/// module notes).
#[cfg(target_os = "linux")]
pub fn confine_serving(configure: &Configure, read: &[PathBuf]) -> Result<(bool, &'static str), String> {
    confine_to(configure, read)
}

#[cfg(target_os = "linux")]
fn confine_to(configure: &Configure, read: &[PathBuf]) -> Result<(bool, &'static str), String> {
    use landlock::{
        make_bitflags, path_beneath_rules, Access, AccessFs, AccessNet, CompatLevel, Compatible, RestrictSelfAttr,
        Ruleset, RulesetAttr, RulesetCreatedAttr, RulesetStatus, Scope, ABI,
    };
    // ABI 9 handles connecting to a pathname Unix socket (granted nowhere); an older kernel takes what it has
    let abi = ABI::V9;
    let exe = std::env::current_exe().ok();
    let mut reach = reach(configure, exe.as_deref());
    reach.data = existing(reach.data.into_iter().chain(read.iter().cloned()).collect());
    let read = make_bitflags!(AccessFs::{ReadFile | ReadDir});
    let never = make_bitflags!(AccessFs::{
        Execute | MakeChar | MakeBlock | MakeFifo | MakeSock | MakeSym | IoctlDev | ResolveUnix
    });
    let written = AccessFs::from_all(abi) & !never;
    let devices = make_bitflags!(AccessFs::{ReadFile | WriteFile | ReadDir | IoctlDev});
    let status = Ruleset::default()
        .set_compatibility(CompatLevel::BestEffort)
        .handle_access(AccessFs::from_all(abi))
        .and_then(|ruleset| ruleset.handle_access(AccessNet::from_all(abi)))
        .and_then(|ruleset| ruleset.scope(Scope::from_all(abi)))
        .and_then(|ruleset| ruleset.create())
        .and_then(|ruleset| ruleset.add_rules(path_beneath_rules(&reach.data, read)))
        .and_then(|ruleset| ruleset.add_rules(path_beneath_rules(&reach.system, read)))
        .and_then(|ruleset| ruleset.add_rules(path_beneath_rules(&reach.write, written)))
        .and_then(|ruleset| ruleset.add_rules(path_beneath_rules(&reach.devices, devices)))
        // the threads started before it too (a GPU driver's, at the hello), where the kernel can (ABI 8)
        .and_then(|ruleset| ruleset.all_threads(true))
        .and_then(|ruleset| ruleset.restrict_self())
        .map_err(|error| error.to_string())?;
    Ok(match status.ruleset {
        RulesetStatus::NotEnforced => (false, how_held(None, false)),
        full => (
            true,
            how_held(Some(full == RulesetStatus::FullyEnforced), status.all_threads),
        ),
    })
}

/// How Landlock holds the process, for the log and the status: `full` whether every right it asks for is held (`None`:
/// nothing is), and `all_threads` whether every thread is, as the kernel answered.
#[cfg_attr(not(target_os = "linux"), allow(dead_code))]
fn how_held(full: Option<bool>, all_threads: bool) -> &'static str {
    match (full, all_threads) {
        (None, _) => "not supported by this kernel",
        (Some(true), true) => "fully enforced, on every thread",
        (Some(false), true) => "partly enforced (a kernel without every Landlock ABI it asks), on every thread",
        (Some(_), false) => {
            "partly enforced, on the engine's threads only: a kernel before Landlock's ABI 8 does not hold those a GPU \
             driver started before"
        }
    }
}

/// Landlock is Linux's; elsewhere the helper reads what its user may.
#[cfg(not(target_os = "linux"))]
pub fn confine(_configure: &Configure) -> Result<(bool, &'static str), String> {
    Ok((false, "not available on this system (Linux only)"))
}

/// Landlock is Linux's; elsewhere the serving helper reads and binds what its user may.
#[cfg(not(target_os = "linux"))]
pub fn confine_serving(_configure: &Configure, _read: &[PathBuf]) -> Result<(bool, &'static str), String> {
    Ok((false, "not available on this system (Linux only)"))
}

/// No socket made from here on, by any thread (see the module notes): `socket` and `io_uring_setup` answer `EACCES`.
///
/// # Errors
///
/// The system has no seccomp, or its architecture is not one the filter is built for.
#[cfg(all(target_os = "linux", target_pointer_width = "64"))]
pub fn no_new_sockets() -> Result<(), String> {
    use std::collections::BTreeMap;

    use seccompiler::{apply_filter_all_threads, BpfProgram, SeccompAction, SeccompFilter, TargetArch};
    let arch = TargetArch::try_from(std::env::consts::ARCH).map_err(|error| error.to_string())?;
    // a syscall with no rule's conditions is matched at every call
    let refused = BTreeMap::from([(libc::SYS_socket, Vec::new()), (libc::SYS_io_uring_setup, Vec::new())]);
    let filter = SeccompFilter::new(
        refused,
        SeccompAction::Allow,
        SeccompAction::Errno(libc::EACCES.unsigned_abs()),
        arch,
    )
    .and_then(BpfProgram::try_from)
    .map_err(|error| error.to_string())?;
    apply_filter_all_threads(&filter).map_err(|error| error.to_string())
}

/// seccomp's filter is built for Linux on a 64-bit machine.
#[cfg(not(all(target_os = "linux", target_pointer_width = "64")))]
pub fn no_new_sockets() -> Result<(), String> {
    Err("not available on this system (Linux on a 64-bit machine only)".to_string())
}

#[cfg(test)]
#[path = "sandbox_tests.rs"]
mod tests;
