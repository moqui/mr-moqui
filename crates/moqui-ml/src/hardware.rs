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

//! Hardware detection (plans/archive/Machine-Learning.md §2.4): `moqui_ml_meta::hardware`, which has no candle
//! (plans/archive/ML-Helper.md §2.1), at its old path, with [`detect`] for this binary: what it was built with, and in
//! a metal build the Metal device candle opens.

pub use moqui_ml_meta::hardware::*;

use crate::device;

/// Everything, for the page. Runs `nvidia-smi` when it is on the `PATH` (for at most a few seconds).
pub fn detect() -> Hardware {
    detect_with(&device::built_with(), metal_gpu)
}

/// The Metal device through candle in a metal build: its name and working set, used.
#[cfg(all(feature = "metal", target_vendor = "apple"))]
fn metal_gpu() -> Option<Gpu> {
    use objc2_metal::MTLDevice;
    let device = device::device(device::Engine::Candle, device::DeviceKind::Metal(0)).ok()?;
    let Some(candle_core::Device::Metal(metal)) = device.as_candle() else {
        return None;
    };
    let raw = metal.metal_device();
    let total = raw.recommended_max_working_set_size() as u64;
    let allocated = raw.current_allocated_size() as u64;
    Some(Gpu {
        name: raw.as_ref().name().to_string(),
        vendor: GpuVendor::Apple,
        total_bytes: Some(total),
        free_bytes: Some(total.saturating_sub(allocated)),
        used: true,
        source: "metal".to_string(),
        pci: None,
    })
}

/// No Metal device without a metal build on Apple's systems.
#[cfg(not(all(feature = "metal", target_vendor = "apple")))]
fn metal_gpu() -> Option<Gpu> {
    None
}

#[cfg(test)]
#[path = "hardware_tests.rs"]
mod tests;
