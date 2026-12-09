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
    assert!(device(Engine::Candle, DeviceKind::Cpu).unwrap().is_cpu());
    let auto = device(Engine::Candle, DeviceKind::Auto).unwrap();
    if !built_with().metal && !built_with().cuda {
        assert!(auto.is_cpu());
    }
    assert_eq!(device_name(&Device::Cpu), "cpu");
}

#[test]
fn a_gpu_not_built_in_is_refused() {
    if !built_with().cuda {
        let err = device(Engine::Candle, DeviceKind::Cuda(0)).unwrap_err().to_string();
        assert!(err.contains("not built with cuda"), "{err}");
    }
    if !built_with().metal {
        assert!(device(Engine::Candle, DeviceKind::Metal(0)).is_err());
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
    if let Ok(gpu) = device(Engine::Candle, DeviceKind::Metal(0)) {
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
    let gpu = device(Engine::Candle, DeviceKind::Cuda(0)).unwrap_or_else(|e| panic!("{e}"));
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

/// Two sessions asking for Metal get one device, so weights the cache loaded for the first serve the second.
#[test]
#[ignore = "needs --features metal and a Metal GPU"]
fn two_sessions_share_one_metal_device() {
    let Ok(first) = device(Engine::Candle, DeviceKind::Metal(0)) else {
        return;
    };
    let second = device(Engine::Candle, DeviceKind::Metal(0)).unwrap();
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
