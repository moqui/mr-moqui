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

//! Windows readings: the memory.

use windows_sys::Win32::System::SystemInformation::{GlobalMemoryStatusEx, MEMORYSTATUSEX};

use super::Memory;

/// The physical memory, and of it what is available: free, and the standby pages the system gives up when asked.
pub(super) fn memory() -> Memory {
    let mut status = MEMORYSTATUSEX {
        dwLength: size_of::<MEMORYSTATUSEX>() as u32,
        ..MEMORYSTATUSEX::default()
    };
    // SAFETY: `status` is the structure the call fills, plain numbers, with its size in `dwLength` as it asks.
    if unsafe { GlobalMemoryStatusEx(&raw mut status) } == 0 {
        return Memory::default();
    }
    Memory {
        total_bytes: Some(status.ullTotalPhys),
        available_bytes: Some(status.ullAvailPhys),
    }
}
