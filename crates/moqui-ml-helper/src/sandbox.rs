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

//! The helper's limits on itself (plans/ML-Helper.md §2.1, "The helper is confined"), each through a safe API and
//! each logged, never fatal, when the system does not have it (as mr-gpl-helper's media helper does).
//!
//! - **No core dump** ([`no_core_dumps`], every Unix): a crash does not write the weights or a caller's text to disk.
//! - **Landlock** ([`confine`], Linux): once, after the configure and before the first session, the process is held
//!   to reading the models (`ml@models-location`, `ml@model-roots`), the components' script libraries and model
//!   scripts and the system's libraries and device files, and to writing only its kernel cache and its spill directory
//!   (its tmp); no TCP. Landlock only tightens and cannot be lifted, so a configure is taken once. GPU drivers open
//!   their device files under `/dev` (read, written and their ioctls) and read `/proc` and `/sys`; a driver's own
//!   cache under the home directory is not written (each falls back to compiling again).

use std::path::{Path, PathBuf};

use moqui_ml_proto::message::Configure;

/// No core dump, its hard limit kept. Whether it was set, for the log.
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
        .map_err(|error| error.to_string())
    }
    #[cfg(not(unix))]
    Ok(())
}

/// The directories `configure` lets the helper read and those it lets it write, each that exists (the kernel cache and
/// the spill directory made first).
pub fn roots(configure: &Configure) -> (Vec<PathBuf>, Vec<PathBuf>) {
    let engine = &configure.engine;
    let mut read: Vec<PathBuf> = vec![engine.models_location.clone()];
    read.extend(engine.model_roots.iter().cloned());
    read.extend(configure.lib_roots.iter().cloned());
    read.extend(configure.script_roots.iter().cloned());
    // the system's libraries, its configuration (the dynamic linker's cache, a GPU's driver files) and its tables
    read.extend(
        ["/usr", "/lib", "/lib32", "/lib64", "/etc", "/opt", "/proc", "/sys"]
            .iter()
            .map(PathBuf::from),
    );
    if let Some(dir) = std::env::current_exe().ok().as_deref().and_then(Path::parent) {
        read.push(dir.to_path_buf());
    }
    let mut write = Vec::new();
    // the kernel cache is Burn's GPU kernels': made and written only when sessions run on Burn
    let burn = configure.engine.engine == moqui_ml_proto::types::TensorEngine::Burn;
    let kernel_cache = configure.kernel_cache.as_ref().filter(|_| burn);
    for dir in [kernel_cache, configure.spill.as_ref()].into_iter().flatten() {
        if let Err(error) = std::fs::create_dir_all(dir) {
            tracing::warn!("{} was not made: {error}", dir.display());
        }
        write.push(dir.clone());
    }
    let exists = |dirs: Vec<PathBuf>| -> Vec<PathBuf> {
        let mut kept: Vec<PathBuf> = Vec::new();
        for dir in dirs {
            if dir.exists() && !kept.contains(&dir) {
                kept.push(dir);
            }
        }
        kept
    };
    (exists(read), exists(write))
}

/// Holds the process to `configure`'s directories (see the module notes). Whether it is enforced, and how, for the log.
#[cfg(target_os = "linux")]
pub fn confine(configure: &Configure) -> Result<(bool, &'static str), String> {
    use landlock::{
        make_bitflags, path_beneath_rules, Access, AccessFs, AccessNet, CompatLevel, Compatible, Ruleset, RulesetAttr,
        RulesetCreatedAttr, RulesetStatus, ABI,
    };
    let abi = ABI::V5;
    let (read, write) = roots(configure);
    let denied = make_bitflags!(AccessFs::{Execute | MakeChar | MakeBlock | MakeFifo | MakeSock | MakeSym | IoctlDev});
    let written = AccessFs::from_all(abi) & !denied;
    let devices = make_bitflags!(AccessFs::{ReadFile | WriteFile | ReadDir | IoctlDev});
    let status = Ruleset::default()
        .set_compatibility(CompatLevel::BestEffort)
        .handle_access(AccessFs::from_all(abi))
        .and_then(|ruleset| ruleset.handle_access(AccessNet::from_all(abi)))
        .and_then(|ruleset| ruleset.create())
        .and_then(|ruleset| ruleset.add_rules(path_beneath_rules(&read, AccessFs::from_read(abi))))
        .and_then(|ruleset| ruleset.add_rules(path_beneath_rules(&write, written)))
        .and_then(|ruleset| ruleset.add_rules(path_beneath_rules(["/dev"], devices)))
        .and_then(|ruleset| ruleset.restrict_self())
        .map_err(|error| error.to_string())?;
    Ok(match status.ruleset {
        RulesetStatus::FullyEnforced => (true, "fully enforced"),
        RulesetStatus::PartiallyEnforced => (true, "partly enforced (an older kernel)"),
        RulesetStatus::NotEnforced => (false, "not supported by this kernel"),
    })
}

/// Landlock is Linux's; elsewhere the helper reads what its user may.
#[cfg(not(target_os = "linux"))]
pub fn confine(_configure: &Configure) -> Result<(bool, &'static str), String> {
    Ok((false, "not available on this system (Linux only)"))
}
