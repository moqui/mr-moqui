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

use super::*;

/// The names parse in moqui-ml-meta (its tests); a bad one is a device error here, said as before.
#[test]
fn a_bad_device_name_is_a_device_error() {
    let error: Error = DeviceKind::parse("opencl").unwrap_err().into();
    assert!(matches!(&error, Error::Device(_)), "{error:?}");
    assert_eq!(
        error.to_string(),
        "device: unknown device 'opencl': cpu, metal, cuda, vulkan or auto"
    );
    assert_eq!(
        DeviceKind::parse("cuda:x").unwrap_err().to_string(),
        Error::Device("bad device ordinal in 'cuda:x'".to_string()).to_string()
    );
}

#[test]
fn cpu_is_always_there_and_auto_finds_a_device() {
    assert!(built_with().cpu);
    assert_eq!(built_with().names()[0], "cpu");
    assert!(device(DeviceKind::Cpu).unwrap().is_cpu());
    let auto = device(DeviceKind::Auto).unwrap();
    // a GPU only where the build has one: candle's Vulkan takes a discrete GPU, or one that beat the CPU, when there is
    if !built_with().metal && !built_with().cuda && !built_with().vulkan {
        assert!(auto.is_cpu());
    }
    assert_eq!(device_name(&Device::Cpu), "cpu");
}

#[test]
fn a_gpu_not_built_in_is_refused() {
    if !built_with().cuda {
        let err = device(DeviceKind::Cuda(0)).unwrap_err().to_string();
        assert!(err.contains("not built with cuda"), "{err}");
    }
    if !built_with().metal {
        assert!(device(DeviceKind::Metal(0)).is_err());
    }
}

/// A driver that refuses the binary's PTX is named with what to do about it; another refusal is told as it is.
#[test]
fn a_cuda_device_that_refuses_the_kernels_says_why() {
    let ptx = cuda_refused(
        1,
        "DriverError(CUDA_ERROR_UNSUPPORTED_PTX_VERSION, \"the provided PTX was compiled with an unsupported toolchain.\")",
    );
    assert!(
        ptx.starts_with("cuda:1 cannot run this binary's kernels: DriverError"),
        "{ptx}"
    );
    assert!(
        ptx.contains("newer than the driver supports") && ptx.contains("update the driver"),
        "{ptx}"
    );
    let other = cuda_refused(0, "out of memory");
    assert_eq!(other, "cuda:0 cannot run this binary's kernels: out of memory");
}

/// With the metal feature on a Mac, the fused blocks give the CPU's answers on the GPU (within 1e-4).
#[test]
#[ignore = "needs --features metal and a Metal GPU; candle compiles its kernels first, about 10 s"]
fn fused_blocks_run_on_metal_when_built() {
    if let Ok(gpu) = device(DeviceKind::Metal(0)) {
        fused_blocks_give_the_cpus_answers_on(&gpu);
    }
}

/// With the cuda feature and an NVIDIA GPU, the fused blocks give the CPU's answers on it (within 1e-4); a device that
/// cannot run the binary's kernels fails with why.
#[test]
#[ignore = "needs --features cuda (and the CUDA toolkit to build) and an NVIDIA GPU"]
fn fused_blocks_run_on_cuda_when_built() {
    if !built_with().cuda {
        return;
    }
    let gpu = device(DeviceKind::Cuda(0)).unwrap_or_else(|e| panic!("{e}"));
    fused_blocks_give_the_cpus_answers_on(&gpu);
}

fn fused_blocks_give_the_cpus_answers_on(gpu: &Device) {
    use crate::ops::{rms_norm, rope_at, scaled_dot_product_attention, RopeStyle, SdpaOptions};
    use crate::testdata::{assert_close, tensor};
    let on = |name: &str| tensor("ops", name).to_device(gpu).unwrap();
    let opts = SdpaOptions {
        causal: crate::ops::attention::Causal::TopLeft,
        ..Default::default()
    };
    let out = scaled_dot_product_attention(&on("sdpa_q"), &on("sdpa_kg"), &on("sdpa_vg"), &opts).unwrap();
    assert_close(
        &out.to_device(&Device::Cpu).unwrap(),
        &tensor("ops", "sdpa_gqa_causal"),
        1e-4,
        1e-4,
        "sdpa",
    );
    let mask = on("sdpa_bool_mask").to_dtype(crate::tensor::DType::U8).unwrap();
    let opts = SdpaOptions {
        attn_mask: Some(&mask),
        ..Default::default()
    };
    let out = scaled_dot_product_attention(&on("sdpa_q"), &on("sdpa_k"), &on("sdpa_v"), &opts).unwrap();
    assert_close(
        &out.to_device(&Device::Cpu).unwrap(),
        &tensor("ops", "sdpa_bool"),
        1e-4,
        1e-4,
        "sdpa mask",
    );
    let out = rms_norm(&on("norm_x"), Some(&on("norm_w")), 1e-6).unwrap();
    assert_close(
        &out.to_device(&Device::Cpu).unwrap(),
        &tensor("ops", "rms_norm"),
        1e-4,
        1e-4,
        "rms_norm",
    );
    let out = rope_at(&on("rope_x"), 3, 1_000_000.0, RopeStyle::Half).unwrap();
    assert_close(
        &out.to_device(&Device::Cpu).unwrap(),
        &tensor("ops", "rope_half"),
        1e-4,
        1e-4,
        "rope",
    );
}

/// What a dropped tensor held on `gpu` is the system's again once [`give_back`] is asked, as a session's end does.
fn gives_back_what_was_dropped(gpu: &Device) {
    let free = || gpu_memory(gpu).and_then(|memory| memory.available_bytes).unwrap();
    // 1 GiB, and half of it for a margin: the figure is the device's, which the other tests use meanwhile
    let held = Tensor::zeros((256 << 20,), DType::F32, gpu).unwrap();
    let while_held = free();
    drop(held);
    give_back();
    assert!(
        free() > while_held + (512 << 20),
        "{} free, {while_held} while held",
        free()
    );
}

#[test]
#[ignore = "needs --features metal and a Metal GPU"]
fn metal_gives_back_what_was_dropped() {
    if let Ok(gpu) = device(DeviceKind::Metal(0)) {
        gives_back_what_was_dropped(&gpu);
    }
}

/// The driver's memory pool keeps what `cuMemFreeAsync` freed until the device is next waited for: the second GPU's
/// too, where a model had layers on both.
#[test]
#[ignore = "needs --features cuda and an NVIDIA GPU"]
fn cuda_gives_back_what_was_dropped() {
    for gpu in [0, 1].into_iter().filter_map(|n| device(DeviceKind::Cuda(n)).ok()) {
        gives_back_what_was_dropped(&gpu);
    }
}

/// A weight quantized at load is made on the CPU and held on the GPU, which multiplies it so.
#[test]
#[ignore = "needs --features cuda or vulkan and a GPU"]
fn a_load_quantizes_for_a_gpu() {
    use crate::tensor::{DType, Tensor};
    let kinds = [DeviceKind::Cuda(0), DeviceKind::Vulkan(0)];
    let Some(gpu) = kinds.into_iter().find_map(|kind| device(kind).ok()) else {
        return;
    };
    let dir = std::env::temp_dir().join(format!("moqui-ml-quantize-gpu-{}", std::process::id()));
    std::fs::create_dir_all(&dir).unwrap();
    let file = dir.join("model.safetensors");
    let values: Vec<f32> = (0..64 * 512)
        .map(|i| ((i * 7919) % 2003) as f32 / 1001.0 - 1.0)
        .collect();
    let weight = Tensor::from_vec(values, (64, 512), &Device::Cpu).unwrap();
    crate::tensor::save_safetensors(&std::collections::HashMap::from([("a", weight.clone())]), &file).unwrap();
    let x = Tensor::ones((3, 512), DType::F32, &Device::Cpu).unwrap();
    let wanted: Vec<f32> = x
        .matmul(&weight.t().unwrap())
        .unwrap()
        .flatten_all()
        .unwrap()
        .to_vec1()
        .unwrap();
    for (quantize, near) in [
        (crate::weights::Quantize::Q8_0, 0.3),
        (crate::weights::Quantize::Q4K, 3.0),
    ] {
        let options = crate::weights::LoadOptions {
            device: gpu.clone(),
            quantize_gpu: Some(quantize),
            ..Default::default()
        };
        let sd = crate::weights::load(std::slice::from_ref(&file), &options).unwrap();
        let layer = crate::ops::Linear::new(sd.matmul("a").unwrap(), None);
        assert!(sd.is_quantized("a").unwrap());
        let y = layer.forward(&x.to_device(&gpu).unwrap()).unwrap();
        let y: Vec<f32> = y
            .to_dtype(DType::F32)
            .unwrap()
            .flatten_all()
            .unwrap()
            .to_vec1()
            .unwrap();
        let worst = y.iter().zip(&wanted).map(|(a, b)| (a - b).abs()).fold(0.0, f32::max);
        assert!(worst < near, "{quantize:?}: {worst}");
    }
    let _ = std::fs::remove_dir_all(&dir);
}

/// Two sessions asking for Metal get one device, so weights the cache loaded for the first serve the second.
#[test]
#[ignore = "needs --features metal and a Metal GPU"]
fn two_sessions_share_one_metal_device() {
    let Ok(first) = device(DeviceKind::Metal(0)) else {
        return;
    };
    let second = device(DeviceKind::Metal(0)).unwrap();
    assert!(first.same_device(&second));
    let file = crate::testdata::dir("weights").join("tiny.safetensors");
    let opts = |d: &Device| crate::weights::LoadOptions {
        device: d.clone(),
        dtype: Some(crate::tensor::DType::F32),
        ..Default::default()
    };
    let one = crate::weights::load(std::slice::from_ref(&file), &opts(&first)).unwrap();
    let two = crate::weights::load(std::slice::from_ref(&file), &opts(&second)).unwrap();
    assert!(one.same_load(&two));
    let x = crate::tensor::Tensor::ones((1, 3), crate::tensor::DType::F32, &second).unwrap();
    let w = two.get("model.layers.0.weight").unwrap();
    let y = x.matmul(&w.t().unwrap()).unwrap();
    assert_eq!(y.dims(), [1, 2]);
}

fn gpu(ordinal: usize, name: &str, kind: &str) -> VulkanGpu {
    VulkanGpu {
        ordinal,
        name: name.to_string(),
        vendor_id: if kind == "discrete" { 0x10de } else { 0x1002 },
        device_id: 0,
        discrete: kind == "discrete",
        integrated: kind == "integrated",
        memory: 16 << 30,
        pci_address: None,
        driver: String::new(),
    }
}

/// `auto` on candle's Vulkan (plans/archive/Candle-Vulkan.md V6, VK4): the first discrete GPU; one that is not discrete
/// (integrated, virtual, other) only alone and only when it won its probe; else none (the CPU).
#[test]
fn auto_takes_a_discrete_vulkan_gpu_then_another_that_won_its_probe() {
    let both = [
        gpu(0, "NVIDIA GeForce RTX 5070 Ti", "discrete"),
        gpu(1, "NVIDIA GeForce RTX 5060 Ti", "discrete"),
        gpu(2, "AMD Radeon Graphics (RADV RAPHAEL_MENDOCINO)", "integrated"),
    ];
    assert_eq!(auto_vulkan(&both, |_| true), Some(0));
    assert_eq!(
        auto_vulkan(&both, |_| false),
        Some(0),
        "the discrete GPU needs no probe"
    );
    for kind in ["integrated", "virtual", "other"] {
        let alone = [gpu(0, "a GPU", kind)];
        assert_eq!(auto_vulkan(&alone, |_| true), Some(0), "{kind}");
        assert_eq!(auto_vulkan(&alone, |_| false), None, "{kind} lost its probe: the CPU");
    }
    assert_eq!(auto_vulkan(&[], |_| true), None);
}

/// The probe runs only where a GPU that is not discrete would be `auto`'s: not beside a CUDA or Metal GPU or a
/// discrete Vulkan one; a virtual GPU is probed as an integrated one is.
#[test]
fn a_gpu_is_weighed_only_when_no_discrete_one_is_there() {
    let igpu = gpu(0, "Intel(R) Graphics", "integrated");
    assert_eq!(probed_alone(false, false, std::slice::from_ref(&igpu)), Some(0));
    assert_eq!(
        probed_alone(true, false, std::slice::from_ref(&igpu)),
        None,
        "CUDA first"
    );
    assert_eq!(
        probed_alone(false, true, std::slice::from_ref(&igpu)),
        None,
        "Metal first"
    );
    let with_discrete = [
        gpu(0, "Radeon RX 7900", "discrete"),
        gpu(1, "Intel(R) Graphics", "integrated"),
    ];
    assert_eq!(probed_alone(false, false, &with_discrete), None);
    assert_eq!(
        probed_alone(false, false, &[gpu(0, "a virtio GPU", "virtual")]),
        Some(0)
    );
    assert_eq!(probed_alone(false, false, &[]), None);
    assert_eq!(probed_gpu_won(5), None, "not weighed");
}
