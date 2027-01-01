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

//! What the model tests share (plans/archive/ML-Burn-Engine.md §3, B4): the device of the tiny-weight tests,
//! `MOQUI_ML_TEST_DEVICE` (`cpu`, the default), and the devices the real models run on, each with whether it is held
//! to the reference's tolerance.
//! Each test binary uses a part of it.

#![allow(dead_code)]

pub mod js;

use moqui_ml::device::DeviceKind;
use serde_json::{json, Value};

/// The device the tiny-weight tests run on.
pub fn tiny_device() -> DeviceKind {
    let name = std::env::var("MOQUI_ML_TEST_DEVICE").unwrap_or_else(|_| "cpu".to_string());
    DeviceKind::parse(&name).expect("MOQUI_ML_TEST_DEVICE: a device name")
}

/// The device for `kind`, opened.
pub fn device(kind: DeviceKind) -> moqui_ml::tensor::Device {
    moqui_ml::device::device(kind).expect("the test device")
}

/// A device the real models run on: its label, kind, the session's settings (a dtype) and whether the numbers are held
/// to the reference's tolerance (a half precision one is checked looser).
pub struct RealDevice {
    pub name: String,
    pub kind: DeviceKind,
    pub settings: Value,
    pub strict: bool,
}

fn real(name: &str, kind: DeviceKind, settings: Value, strict: bool) -> RealDevice {
    RealDevice {
        name: name.to_string(),
        kind,
        settings,
        strict,
    }
}

/// The devices the real models run on, as this test binary was built: the CPU (with Accelerate in an `accelerate`
/// build), Metal, CUDA and Vulkan at f32 and the checkpoint's bf16 (Vulkan's first GPU, or the one
/// `MOQUI_ML_TEST_DEVICE` names). `MOQUI_ML_TEST_DEVICE`, when set to a GPU, keeps that GPU's alone.
pub fn real_devices() -> Vec<RealDevice> {
    let mut list = Vec::new();
    let cpu = if cfg!(feature = "accelerate") {
        "cpu+accelerate f32"
    } else {
        "cpu f32"
    };
    list.push(real(cpu, DeviceKind::Cpu, json!({}), true));
    if cfg!(feature = "metal") {
        list.push(real("metal f32", DeviceKind::Metal(0), json!({"dtype": "f32"}), true));
        list.push(real("metal bf16", DeviceKind::Metal(0), json!({}), false));
    }
    if cfg!(feature = "cuda") {
        list.push(real("cuda f32", DeviceKind::Cuda(0), json!({"dtype": "f32"}), true));
        list.push(real("cuda bf16", DeviceKind::Cuda(0), json!({}), false));
    }
    if cfg!(feature = "vulkan") {
        let kind = match tiny_device() {
            DeviceKind::Vulkan(n) => DeviceKind::Vulkan(n),
            _ => DeviceKind::Vulkan(0),
        };
        let name = kind.name();
        list.push(real(&format!("{name} f32"), kind, json!({"dtype": "f32"}), true));
        list.push(real(&format!("{name} bf16"), kind, json!({}), false));
    }
    let only = tiny_device();
    if only != DeviceKind::Cpu && only != DeviceKind::Auto {
        list.retain(|d| d.kind == only);
    }
    assert!(
        !list.is_empty(),
        "MOQUI_ML_TEST_DEVICE {only:?} is none of the devices in this build"
    );
    list
}

/// On Vulkan, prints the ops that ran on the CPU since the last call (a model's ops without a Vulkan kernel
/// yet, plans/archive/Candle-Vulkan.md), and clears the counts; on other devices nothing.
pub fn print_vulkan_fallbacks(name: &str, kind: DeviceKind) {
    if !matches!(kind, DeviceKind::Vulkan(_)) {
        return;
    }
    let counts = moqui_ml::candle_core::vulkan::fallback_counts();
    moqui_ml::candle_core::vulkan::reset_fallback_counts();
    println!("  {name}: ops run on the CPU (count): {counts:?}");
}

/// On candle's Vulkan with `CANDLE_VULKAN_PROFILE=1` (set when the device opened), prints the GPU time by kernel since
/// the last call, the most first, and clears it; otherwise nothing.
pub fn print_vulkan_profile(name: &str, kind: DeviceKind) {
    if !matches!(kind, DeviceKind::Vulkan(_)) {
        return;
    }
    let profile = moqui_ml::candle_core::vulkan::take_profile();
    if profile.is_empty() {
        return;
    }
    let total: f64 = profile.iter().filter(|p| !p.0.starts_with('(')).map(|p| p.2).sum();
    println!("  {name}: GPU time {total:.1} ms");
    for (kernel, count, ms) in profile.iter().take(16) {
        println!("    {kernel:<24} {count:>7} {ms:>9.2} ms {:>5.1}%", ms / total * 100.0);
    }
}
