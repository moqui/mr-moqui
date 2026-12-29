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

//! A media helper's resident memory (plans/archive/Media.md §2.2 "Processes"): on Linux the helper holds itself to its limit
//! (`setrlimit`), so nothing is read; on macOS, which enforces no address-space limit, the pool reads the helper's
//! resident memory while a job runs and ends a helper past its limit. A trait, so the tests give a figure of their own.

use std::sync::Mutex;

/// Reads a process's resident memory.
pub(crate) trait ResidentMemory: Send + Sync {
    /// The resident bytes of the process `pid`; none when it is not known (no pid, a process gone).
    fn resident_bytes(&self, pid: Option<u32>) -> Option<u64>;
}

/// Whether the pool reads the helper's memory on this system: where the helper cannot hold itself to its limit.
pub(crate) fn watched_here() -> bool {
    !cfg!(target_os = "linux")
}

/// The process table through `sysinfo`, refreshing only the one process each read.
pub(crate) struct SystemMemory {
    /// None when the system's process table cannot be read, which is logged.
    system: Mutex<Option<sysinfo::System>>,
}

impl SystemMemory {
    pub(crate) fn new() -> SystemMemory {
        SystemMemory {
            system: Mutex::new(
                sysinfo::System::new()
                    .map_err(|err| tracing::error!("the media helper's memory cannot be read: {err}"))
                    .ok(),
            ),
        }
    }
}

impl ResidentMemory for SystemMemory {
    fn resident_bytes(&self, pid: Option<u32>) -> Option<u64> {
        let pid = sysinfo::Pid::from_u32(pid?);
        let mut system = self.system.lock().unwrap_or_else(std::sync::PoisonError::into_inner);
        let system = system.as_mut()?;
        system.refresh_processes_specifics(
            sysinfo::ProcessesToUpdate::Some(&[pid]),
            true,
            sysinfo::ProcessRefreshKind::nothing().with_memory(),
        );
        system.process(pid).map(sysinfo::Process::memory)
    }
}
