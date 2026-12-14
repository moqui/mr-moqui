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

use super::linux::{parse_cpuinfo, parse_meminfo, rss_file, with_cgroup, Mapped};
use super::macos::{parse_sysctl, parse_vm_stat};
use super::*;

fn cpu_only() -> BuiltWith {
    BuiltWith {
        cpu: true,
        metal: false,
        cuda: false,
        vulkan: false,
        accelerate: false,
    }
}

/// A Metal device a metal build opened is the first GPU, used; without one Apple silicon's GPU is named, not used.
#[test]
fn a_metal_device_passed_in_is_the_apple_gpu() {
    let metal = Gpu {
        name: "Apple M9".to_string(),
        vendor: GpuVendor::Apple,
        total_bytes: Some(1 << 30),
        free_bytes: Some(1 << 29),
        used: true,
        source: "metal".to_string(),
        pci: None,
    };
    let built = BuiltWith {
        metal: true,
        ..cpu_only()
    };
    let hardware = detect_with(&built, || Some(metal.clone()));
    assert_eq!(hardware.gpus.first(), Some(&metal));
    assert_eq!(hardware.built_with, ["cpu", "metal"]);
    assert!(
        !hardware.hints.iter().any(|h| h.starts_with("Apple M9")),
        "{:?}",
        hardware.hints
    );
}

#[test]
fn detection_reports_this_machine() {
    let hardware = detect_with(&cpu_only(), || None);
    assert!(hardware.cpu.logical_cores >= 1);
    if let Some(physical) = hardware.cpu.physical_cores {
        assert!(physical >= 1 && physical <= hardware.cpu.logical_cores, "{hardware:?}");
    }
    assert_eq!(hardware.built_with.first().map(String::as_str), Some("cpu"));
    if cfg!(any(target_os = "macos", target_os = "linux")) {
        let total = hardware.memory.total_bytes.expect("total memory");
        let available = hardware.memory.available_bytes.expect("available memory");
        assert!(total > 256 * 1024 * 1024, "{total}");
        assert!(available > 0 && available <= total, "{available} of {total}");
        assert!(hardware.cpu.model.is_some(), "{hardware:?}");
    }
    if cfg!(target_arch = "aarch64") {
        assert!(
            hardware.cpu.features.iter().any(|f| f == "neon"),
            "{:?}",
            hardware.cpu.features
        );
    }
    if cfg!(all(target_os = "macos", target_arch = "aarch64")) {
        let gpu = hardware
            .gpus
            .iter()
            .find(|g| g.vendor == GpuVendor::Apple)
            .expect("Apple's GPU");
        assert!(!gpu.used, "{gpu:?}");
        assert!(gpu.name.starts_with("Apple"), "{gpu:?}");
    }
    let json = serde_json::to_value(&hardware).expect("serialisable");
    eprintln!("{json:#}");
    assert!(json["cpu"]["logical_cores"].as_u64().is_some(), "{json}");
}

#[test]
fn nvidia_smi_rows_and_the_hints() {
    let gpus = parse_nvidia_smi(
        "NVIDIA GeForce RTX 4090, 24564, 23000\nTesla T4, 15360 MiB, 15000 MiB\n",
        false,
    );
    assert_eq!(gpus.len(), 2);
    assert_eq!(gpus[0].name, "NVIDIA GeForce RTX 4090");
    assert_eq!(gpus[0].total_bytes, Some(24564 * 1024 * 1024));
    assert_eq!(gpus[1].free_bytes, Some(15000 * 1024 * 1024));
    assert_eq!(gpus[0].pci, None);
    let with_bus = parse_nvidia_smi("NVIDIA GeForce RTX 5070 Ti, 16303, 15800, 00000000:01:00.0\n", true);
    assert_eq!(with_bus[0].pci.as_deref(), Some("0000:01:00.0"));
    assert_eq!(super::pci_address("0000:11:00.0").as_deref(), Some("0000:11:00.0"));
    assert_eq!(super::pci_address("0000:0D:1F.7").as_deref(), Some("0000:0d:1f.7"));
    assert_eq!(super::pci_address("card1"), None);
    let cpu_only = cpu_only();
    let mut all = gpus.clone();
    all.push(Gpu {
        name: "AMD GPU (card1)".to_string(),
        vendor: GpuVendor::Amd,
        total_bytes: None,
        free_bytes: None,
        used: false,
        source: "sysfs".to_string(),
        pci: None,
    });
    let lines = hints(&all, &cpu_only);
    assert_eq!(lines.len(), 3, "{lines:?}");
    assert!(lines[0].contains("a CUDA build would use it"), "{lines:?}");
    assert!(lines[2].starts_with("AMD GPU (card1): not used"), "{lines:?}");
    let cuda = BuiltWith { cuda: true, ..cpu_only };
    assert_eq!(hints(&gpus, &cuda), Vec::<String>::new());
    // a build with candle's Vulkan names it for every GPU CUDA does not take
    let candle_vulkan = BuiltWith {
        vulkan: true,
        ..cpu_only
    };
    let lines = hints(&all, &candle_vulkan);
    assert_eq!(lines.len(), 3, "{lines:?}");
    assert!(lines.iter().all(|line| line.ends_with(CANDLE_VULKAN_HINT)), "{lines:?}");
    let both = BuiltWith {
        cuda: true,
        ..candle_vulkan
    };
    assert_eq!(hints(&all, &both), [format!("AMD GPU (card1): {CANDLE_VULKAN_HINT}")]);
}

#[test]
fn linux_proc_files_parse() {
    let cpuinfo = "processor\t: 0\nmodel name\t: AMD EPYC 7763 64-Core Processor\nphysical id\t: 0\ncore id\t\t: 0\n\n\
                   processor\t: 1\nmodel name\t: AMD EPYC 7763 64-Core Processor\nphysical id\t: 0\ncore id\t\t: 0\n\n\
                   processor\t: 2\nmodel name\t: AMD EPYC 7763 64-Core Processor\nphysical id\t: 0\ncore id\t\t: 1\n";
    assert_eq!(
        parse_cpuinfo(cpuinfo),
        (Some("AMD EPYC 7763 64-Core Processor".to_string()), Some(2))
    );
    assert_eq!(
        parse_cpuinfo("processor : 0\nHardware : BCM2835\n"),
        (Some("BCM2835".to_string()), None)
    );
    let memory = parse_meminfo("MemTotal:       16384000 kB\nMemFree:  100 kB\nMemAvailable:    8192000 kB\n");
    assert_eq!(memory.total_bytes, Some(16_384_000 * 1024));
    assert_eq!(memory.available_bytes, Some(8_192_000 * 1024));
}

/// Mapped file pages a loaded model holds come out of `MemAvailable`, which counts them free resident or not; under a
/// cgroup limit only the part not resident comes out of its room, since `memory.current` counts the resident pages
/// already: a model loaded but not yet called, or experts not yet routed, are not counted free.
#[test]
fn mapped_pages_come_out_of_meminfo_and_the_cgroup_counts_the_rest() {
    const GIB: u64 = 1 << 30;
    let meminfo = Memory {
        total_bytes: Some(64 * GIB),
        available_bytes: Some(40 * GIB),
    };
    let mapped = |bytes, resident| Mapped { bytes, resident };
    let plain = with_cgroup(meminfo, mapped(4 * GIB, None), None, None);
    assert_eq!(plain.available_bytes, Some(36 * GIB));
    // a limit of 16 GiB with 10 in use: all 4 mapped GiB resident (in the 10) leave its 6
    let resident = with_cgroup(meminfo, mapped(4 * GIB, Some(5 * GIB)), Some(16 * GIB), Some(10 * GIB));
    assert_eq!(resident.available_bytes, Some(6 * GIB));
    assert_eq!(resident.total_bytes, Some(16 * GIB));
    // 1 GiB of them resident: the 3 to come are not free
    let lazy = with_cgroup(meminfo, mapped(4 * GIB, Some(GIB)), Some(16 * GIB), Some(10 * GIB));
    assert_eq!(lazy.available_bytes, Some(3 * GIB));
    // no resident figure: none of them counted resident
    let unknown = with_cgroup(meminfo, mapped(4 * GIB, None), Some(16 * GIB), Some(10 * GIB));
    assert_eq!(unknown.available_bytes, Some(2 * GIB));
    // a limit with more room than the host has: the host's figure, less the mapped pages
    let roomy = with_cgroup(meminfo, mapped(4 * GIB, Some(4 * GIB)), Some(60 * GIB), Some(2 * GIB));
    assert_eq!(roomy.available_bytes, Some(36 * GIB));
    assert_eq!(
        rss_file("Name:\tx\nRssAnon:\t  100 kB\nRssFile:\t  2048 kB\n"),
        Some(2048 * 1024)
    );
}

#[test]
fn macos_command_output_parses() {
    let vm_stat =
        "Mach Virtual Memory Statistics: (page size of 16384 bytes)\nPages free:                               10.\n\
                   Pages active:                            500.\nPages inactive:                           20.\n\
                   Pages speculative:                         5.\n";
    assert_eq!(parse_vm_stat(vm_stat, 0), Some(35 * 16384));
    assert_eq!(parse_vm_stat("no header\n", 0), None);
    // mapped weights: with no figure of file pages, all of them come out
    assert_eq!(parse_vm_stat(vm_stat, 30 * 16384), Some(5 * 16384));
    assert_eq!(parse_vm_stat(vm_stat, 40 * 16384), Some(0));
    // 32 file pages, at most 25 of them inactive or speculative: 7 at least are active, not in the figure already
    let with_files = format!("{vm_stat}File-backed pages:                        32.\n");
    assert_eq!(parse_vm_stat(&with_files, 0), Some(35 * 16384));
    assert_eq!(parse_vm_stat(&with_files, 6 * 16384), Some(35 * 16384));
    assert_eq!(parse_vm_stat(&with_files, 30 * 16384), Some(12 * 16384));
    assert_eq!(
        parse_sysctl("Apple M1 Pro\n8\n34359738368\n"),
        (Some("Apple M1 Pro".to_string()), Some(8), Some(34_359_738_368))
    );
    assert_eq!(parse_sysctl(""), (None, None, None));
}
