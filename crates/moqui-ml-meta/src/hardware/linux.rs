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

//! Linux readings (plans/archive/Machine-Learning.md §2.4): `/proc/cpuinfo`, `/proc/meminfo` held to the cgroup v2
//! limit, and the DRM cards of `/sys/class/drm`.

use std::collections::BTreeSet;
use std::fs;
use std::path::Path;

use super::{Gpu, GpuVendor, Memory};

pub(super) fn cpu() -> (Option<String>, Option<usize>) {
    let Ok(text) = fs::read_to_string("/proc/cpuinfo") else {
        return (None, None);
    };
    parse_cpuinfo(&text)
}

/// The model name and the number of distinct (package, core) pairs; ARM kernels give no model name, so the first
/// `Hardware` or `Model` line stands in.
pub(crate) fn parse_cpuinfo(text: &str) -> (Option<String>, Option<usize>) {
    let mut model = None;
    let mut fallback = None;
    let mut cores = BTreeSet::new();
    let mut package = String::new();
    for line in text.lines() {
        let Some((key, value)) = line.split_once(':') else {
            continue;
        };
        let (key, value) = (key.trim(), value.trim());
        match key {
            "model name" if model.is_none() => model = Some(value.to_string()),
            "Hardware" | "Model" if fallback.is_none() && !value.is_empty() => fallback = Some(value.to_string()),
            "physical id" => package = value.to_string(),
            "core id" => {
                cores.insert((package.clone(), value.to_string()));
            }
            _ => {}
        }
    }
    let physical = (!cores.is_empty()).then_some(cores.len());
    (model.or(fallback), physical)
}

pub(super) fn memory(mapped: u64) -> Memory {
    let meminfo = fs::read_to_string("/proc/meminfo")
        .map(|text| parse_meminfo(&text))
        .unwrap_or_default();
    let cgroup = Path::new("/sys/fs/cgroup");
    let max = read_u64(&cgroup.join("memory.max"));
    let current = read_u64(&cgroup.join("memory.current"));
    // only read under a limit, where it matters
    let resident = if mapped > 0 && max.is_some() {
        fs::read_to_string("/proc/self/status")
            .ok()
            .and_then(|text| rss_file(&text))
    } else {
        None
    };
    with_cgroup(
        meminfo,
        Mapped {
            bytes: mapped,
            resident,
        },
        max,
        current,
    )
}

/// The mapped file pages a caller holds (a loaded model's weights) and how many of all this process's file pages are
/// resident (`RssFile`, which the binary's own text and libraries overstate a little).
#[derive(Debug, Clone, Copy, Default)]
pub(crate) struct Mapped {
    pub bytes: u64,
    pub resident: Option<u64>,
}

/// `meminfo`'s figures less the `mapped` pages a loaded model holds, and under a cgroup v2 limit (`max`, with `current`
/// in use) the limit's room where it is smaller. `MemAvailable` counts the mapped pages free whether they are resident
/// (reclaimable page cache) or not (to be read at their first use), so all of them come out of it. The cgroup's
/// `current` counts the resident ones already, its page cache included, so only the part not resident (faulted in
/// later, at a model's first call or an expert's first route, or reclaimed since) comes out of its room; with no
/// resident figure, all of it.
///
/// Right after a fetch, the pages the store wrote are page cache charged to the cgroup, counted in `current` and, until
/// the model faults them in, in the mapped bytes not resident too: counted twice for a while, which errs on the side of
/// refusing.
pub(crate) fn with_cgroup(meminfo: Memory, mapped: Mapped, max: Option<u64>, current: Option<u64>) -> Memory {
    let mut memory = Memory {
        total_bytes: meminfo.total_bytes,
        available_bytes: meminfo.available_bytes.map(|a| a.saturating_sub(mapped.bytes)),
    };
    // Under a cgroup v2 limit the limit is what this process can have.
    if let Some(max) = max {
        memory.total_bytes = Some(memory.total_bytes.map_or(max, |total| total.min(max)));
        if let Some(current) = current {
            let resident = mapped.resident.map_or(0, |r| r.min(mapped.bytes));
            let left = max.saturating_sub(current).saturating_sub(mapped.bytes - resident);
            memory.available_bytes = Some(memory.available_bytes.map_or(left, |available| available.min(left)));
        }
    }
    memory
}

/// `RssFile` of a `/proc/<pid>/status`, in bytes.
pub(crate) fn rss_file(text: &str) -> Option<u64> {
    let line = text.lines().find(|line| line.starts_with("RssFile:"))?;
    let kb: u64 = line["RssFile:".len()..]
        .trim()
        .trim_end_matches("kB")
        .trim()
        .parse()
        .ok()?;
    kb.checked_mul(1024)
}

/// `MemTotal` and `MemAvailable`, in kB in the file.
pub(crate) fn parse_meminfo(text: &str) -> Memory {
    let field = |name: &str| -> Option<u64> {
        let line = text.lines().find(|line| line.starts_with(name))?;
        let value = line[name.len()..].trim().trim_end_matches("kB").trim();
        value.parse::<u64>().ok().map(|kb| kb * 1024)
    };
    Memory {
        total_bytes: field("MemTotal:"),
        available_bytes: field("MemAvailable:"),
    }
}

/// A file holding one number (`max` is none).
fn read_u64(path: &Path) -> Option<u64> {
    fs::read_to_string(path).ok()?.trim().parse().ok()
}

/// Each DRM card (`card0`, not its connectors) by its PCI vendor, with amdgpu's VRAM.
pub(super) fn drm_gpus() -> Vec<Gpu> {
    let Ok(entries) = fs::read_dir("/sys/class/drm") else {
        return Vec::new();
    };
    let mut names: Vec<String> = entries
        .filter_map(Result::ok)
        .map(|entry| entry.file_name().to_string_lossy().into_owned())
        .filter(|name| name.starts_with("card") && !name.contains('-'))
        .collect();
    names.sort();
    let mut gpus = Vec::new();
    for name in names {
        let device = Path::new("/sys/class/drm").join(&name).join("device");
        let Ok(vendor) = fs::read_to_string(device.join("vendor")) else {
            continue;
        };
        let vendor = match vendor.trim() {
            "0x10de" => GpuVendor::Nvidia,
            "0x1002" => GpuVendor::Amd,
            "0x8086" => GpuVendor::Intel,
            _ => GpuVendor::Other,
        };
        let label = match vendor {
            GpuVendor::Nvidia => "NVIDIA",
            GpuVendor::Amd => "AMD",
            GpuVendor::Intel => "Intel",
            _ => "GPU",
        };
        let total = read_u64(&device.join("mem_info_vram_total"));
        let used = read_u64(&device.join("mem_info_vram_used"));
        gpus.push(Gpu {
            name: format!("{label} GPU ({name})"),
            vendor,
            total_bytes: total,
            free_bytes: total.zip(used).map(|(t, u)| t.saturating_sub(u)),
            used: false,
            source: "sysfs".to_string(),
            // the device link's target is the card's PCI directory, named by its address
            pci: fs::canonicalize(&device).ok().and_then(|path| {
                path.file_name()
                    .and_then(|name| super::pci_address(&name.to_string_lossy()))
            }),
        });
    }
    gpus
}
