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

//! A helper process's limits on itself, each through a safe API and each for the caller to log, never fatal, when the
//! system does not have it. The machine learning helper (`moqui-ml-helper`, `sandbox.rs`) and the server's own process
//! that reads one file (`moqui parse`) hold themselves with these.
//!
//! - **No core dump** ([`no_core_dumps`]): a crash does not write what the process held to disk (every Unix), and on
//!   Linux the process is not dumpable, so no core goes to a program the system names (`core_pattern` with a `|`)
//!   either and no other process of the user reads its memory.
//! - **Landlock** ([`confine`], Linux): the process is held to the paths of a [`Reach`], and to nothing else of the
//!   file system; none is executed. No TCP, no abstract Unix socket or signal outside itself, and on a kernel with
//!   Landlock's ABI 9 no pathname Unix socket either. On a kernel with Landlock's ABI 8 every thread of the process is
//!   held, and on one before it the thread that confines and those it starts from then on ([`how_held`]). Landlock only
//!   tightens and cannot be lifted.
//! - **No new socket** ([`no_new_sockets`], Linux on x86_64, aarch64 and riscv64): a seccomp filter answers `socket`
//!   (and `io_uring_setup`, whose operations a filter cannot see) with an error, so the process cannot reach a pathname
//!   Unix socket, such as a local database's, which Landlock before its ABI 9 does not cover, nor send UDP.

use std::path::PathBuf;

/// The device files every process may use, read and written.
pub const PLAIN_DEVICES: &[&str] = &["/dev/null", "/dev/zero", "/dev/full", "/dev/urandom", "/dev/random"];

/// What a process may reach once confined, each path that exists.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Reach {
    /// Read (files and listings), never executed: what it works on.
    pub data: Vec<PathBuf>,
    /// Read, never executed: the system's own libraries and files.
    pub system: Vec<PathBuf>,
    /// Read and written (made, removed, renamed), never executed.
    pub write: Vec<PathBuf>,
    /// Read, written and given ioctls: device files.
    pub devices: Vec<PathBuf>,
}

/// No core dump, its hard limit kept, and on Linux not dumpable, as the server. Whether it was set, for the log.
///
/// # Errors
///
/// The system refused one of them.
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

/// The paths that exist, each once.
pub fn existing(paths: Vec<PathBuf>) -> Vec<PathBuf> {
    let mut kept: Vec<PathBuf> = Vec::new();
    for path in paths {
        if path.exists() && !kept.contains(&path) {
            kept.push(path);
        }
    }
    kept
}

/// Holds the process to `reach` (see the module notes). Whether it is enforced, and how, for the log.
///
/// # Errors
///
/// The kernel refused the rules.
#[cfg(target_os = "linux")]
pub fn confine(reach: &Reach) -> Result<(bool, &'static str), String> {
    use landlock::{
        make_bitflags, path_beneath_rules, Access, AccessFs, AccessNet, CompatLevel, Compatible, RestrictSelfAttr,
        Ruleset, RulesetAttr, RulesetCreatedAttr, RulesetStatus, Scope, ABI,
    };
    // ABI 9 handles connecting to a pathname Unix socket (granted nowhere); an older kernel takes what it has
    let abi = ABI::V9;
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
pub fn how_held(full: Option<bool>, all_threads: bool) -> &'static str {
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

/// Landlock is Linux's; elsewhere the process reads what its user may.
///
/// # Errors
///
/// None.
#[cfg(not(target_os = "linux"))]
pub fn confine(_reach: &Reach) -> Result<(bool, &'static str), String> {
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
