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

//! What the helper sets in its own environment, and the engine its hello says its GPU runs on.

use super::{gpu_engine, set_own_env, vulkan_report};
use moqui_ml::device::{BuiltWith, VulkanGpu};
use moqui_ml::hardware::{Gpu, GpuVendor};
use moqui_ml_proto::types::TensorEngine;

/// CUDA's `cuda:N` is nvidia-smi's GPU N (the PCI bus's order), as the server's detection numbers them.
#[test]
fn the_helper_numbers_cudas_gpus_in_the_pci_buss_order() {
    set_own_env();
    assert_eq!(std::env::var("CUDA_DEVICE_ORDER").as_deref(), Ok("PCI_BUS_ID"));
}

/// Burn's in a build whose only GPU backends are Burn's (the Vulkan helper); candle's where candle has a GPU of its
/// own, its Vulkan included.
#[test]
fn the_hello_names_burn_for_the_gpu_only_where_candle_has_none() {
    let built = |names: &[&str]| BuiltWith::from_names(names);
    assert_eq!(gpu_engine(&built(&["cpu", "burn", "burn-vulkan"])), TensorEngine::Burn);
    assert_eq!(gpu_engine(&built(&["cpu", "vulkan"])), TensorEngine::Candle);
    // with both Vulkans the Vulkan GPUs are Burn's (BuiltWith::candle_vulkan)
    assert_eq!(
        gpu_engine(&built(&["cpu", "vulkan", "burn", "burn-vulkan"])),
        TensorEngine::Burn
    );
    assert_eq!(gpu_engine(&built(&["cpu"])), TensorEngine::Candle);
}

/// A Vulkan GPU takes the hardware report's GPU at its PCI address, else of its name, else what Vulkan says; sysfs'
/// label gives way to Vulkan's name.
#[test]
fn a_vulkan_gpu_is_paired_with_the_report_by_pci_address_then_name() {
    let report = |name: &str, vendor, total: u64, source: &str, pci: Option<&str>| Gpu {
        name: name.to_string(),
        vendor,
        total_bytes: Some(total),
        free_bytes: None,
        used: false,
        source: source.to_string(),
        pci: pci.map(str::to_string),
    };
    let found = [
        report(
            "NVIDIA GeForce RTX 5060 Ti",
            GpuVendor::Nvidia,
            16,
            "nvidia-smi",
            Some("0000:0d:00.0"),
        ),
        report(
            "NVIDIA GeForce RTX 5070 Ti",
            GpuVendor::Nvidia,
            17,
            "nvidia-smi",
            Some("0000:01:00.0"),
        ),
        report("AMD GPU (card2)", GpuVendor::Amd, 2, "sysfs", Some("0000:11:00.0")),
    ];
    let vulkan = |name: &str, vendor_id, pci: Option<&str>| VulkanGpu {
        ordinal: 0,
        name: name.to_string(),
        vendor_id,
        device_id: 0,
        discrete: true,
        integrated: false,
        memory: 99,
        pci_address: pci.map(str::to_string),
        driver: String::new(),
    };
    // by PCI address, whatever the order
    let r = vulkan_report(
        &vulkan("NVIDIA GeForce RTX 5070 Ti", 0x10de, Some("0000:01:00.0")),
        GpuVendor::Nvidia,
        &found,
    );
    assert_eq!(r.total_bytes, Some(17));
    // by name where the driver gives no address
    let r = vulkan_report(
        &vulkan("NVIDIA GeForce RTX 5060 Ti", 0x10de, None),
        GpuVendor::Nvidia,
        &found,
    );
    assert_eq!(r.total_bytes, Some(16));
    // sysfs' entry, named as Vulkan names it
    let radv = "AMD Ryzen 9 9900X 12-Core Processor (RADV RAPHAEL_MENDOCINO)";
    let r = vulkan_report(&vulkan(radv, 0x1002, Some("0000:11:00.0")), GpuVendor::Amd, &found);
    assert_eq!((r.name.as_str(), r.total_bytes), (radv, Some(2)));
    // none: Vulkan's own
    let r = vulkan_report(
        &vulkan("Intel Arc", 0x8086, Some("0000:03:00.0")),
        GpuVendor::Intel,
        &found,
    );
    assert_eq!((r.source.as_str(), r.total_bytes), ("vulkan", Some(99)));
}
