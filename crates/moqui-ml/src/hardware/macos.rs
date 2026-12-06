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

//! macOS readings (plans/Machine-Learning.md §2.4): `sysctl` for the CPU and total memory, Mach's VM statistics for
//! what is available.

use std::ffi::CString;

use super::Memory;

/// A `sysctl` by name read into `size` bytes (`None` when it fails).
fn sysctl_bytes(name: &str, size: usize) -> Option<Vec<u8>> {
    let name = CString::new(name).ok()?;
    let mut buf = vec![0u8; size];
    let mut len = size;
    // SAFETY: `buf` has `len` writable bytes and sysctlbyname writes at most `len`, updating it to what it wrote; the
    // name is a NUL-terminated string that outlives the call; no new value is set.
    let rc = unsafe {
        libc::sysctlbyname(
            name.as_ptr(),
            buf.as_mut_ptr().cast(),
            &mut len,
            std::ptr::null_mut(),
            0,
        )
    };
    if rc != 0 {
        return None;
    }
    buf.truncate(len);
    Some(buf)
}

fn sysctl_string(name: &str) -> Option<String> {
    let bytes = sysctl_bytes(name, 256)?;
    let text = String::from_utf8_lossy(&bytes);
    let text = text.trim_end_matches('\0').trim();
    (!text.is_empty()).then(|| text.to_string())
}

/// An integer `sysctl`, 4 or 8 bytes in the machine's order.
fn sysctl_u64(name: &str) -> Option<u64> {
    let bytes = sysctl_bytes(name, 8)?;
    match bytes.len() {
        8 => Some(u64::from_ne_bytes(bytes.try_into().ok()?)),
        4 => Some(u64::from(u32::from_ne_bytes(bytes.try_into().ok()?))),
        _ => None,
    }
}

pub(super) fn cpu() -> (Option<String>, Option<usize>) {
    let model = sysctl_string("machdep.cpu.brand_string");
    let physical = sysctl_u64("hw.physicalcpu").and_then(|n| usize::try_from(n).ok());
    (model, physical)
}

pub(super) fn memory() -> Memory {
    Memory {
        total_bytes: sysctl_u64("hw.memsize"),
        available_bytes: available(),
    }
}

/// Free and inactive pages (inactive pages are reclaimed before anything swaps; `free_count` includes the speculative
/// ones), as Mach's `host_statistics64` counts them.
#[allow(deprecated)] // libc points Mach at the mach2 crate; these two calls are all that is needed of it
fn available() -> Option<u64> {
    // SAFETY: a zeroed vm_statistics64 is a valid out buffer of HOST_VM_INFO64_COUNT integers, which is the count
    // passed; mach_host_self has no preconditions.
    let (rc, stats) = unsafe {
        let mut stats: libc::vm_statistics64 = std::mem::zeroed();
        let mut count = libc::HOST_VM_INFO64_COUNT;
        let rc = libc::host_statistics64(
            libc::mach_host_self(),
            libc::HOST_VM_INFO64,
            std::ptr::addr_of_mut!(stats).cast(),
            &mut count,
        );
        (rc, stats)
    };
    if rc != libc::KERN_SUCCESS {
        return None;
    }
    // SAFETY: sysconf has no preconditions.
    let page = unsafe { libc::sysconf(libc::_SC_PAGESIZE) };
    let page = u64::try_from(page).ok().filter(|p| *p > 0)?;
    Some((u64::from(stats.free_count) + u64::from(stats.inactive_count)) * page)
}
