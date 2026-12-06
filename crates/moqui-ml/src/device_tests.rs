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

#[test]
fn parses_device_names() {
    assert_eq!(DeviceKind::parse("cpu").unwrap(), DeviceKind::Cpu);
    assert_eq!(DeviceKind::parse("CUDA:1").unwrap(), DeviceKind::Cuda(1));
    assert_eq!(DeviceKind::parse("metal").unwrap(), DeviceKind::Metal(0));
    assert_eq!(DeviceKind::parse("auto").unwrap(), DeviceKind::Auto);
    assert!(DeviceKind::parse("vulkan").is_err());
    assert!(DeviceKind::parse("cuda:x").is_err());
}

#[test]
fn cpu_is_always_there_and_auto_finds_a_device() {
    assert!(built_with().cpu);
    assert_eq!(built_with().names()[0], "cpu");
    assert!(device(DeviceKind::Cpu).unwrap().is_cpu());
    let auto = device(DeviceKind::Auto).unwrap();
    if !built_with().metal && !built_with().cuda {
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

/// With the metal feature on a Mac, the fused blocks give the CPU's answers on the GPU (within 1e-4).
#[test]
#[ignore = "needs --features metal and a Metal GPU; candle compiles its kernels first, about 10 s"]
fn fused_blocks_run_on_metal_when_built() {
    let Ok(gpu) = device(DeviceKind::Metal(0)) else {
        return;
    };
    use crate::ops::{rms_norm, rope_at, scaled_dot_product_attention, RopeStyle, SdpaOptions};
    use crate::testdata::{assert_close, tensor};
    let on = |name: &str| tensor("ops", name).to_device(&gpu).unwrap();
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
    let mask = on("sdpa_bool_mask").to_dtype(candle_core::DType::U8).unwrap();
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
    let Ok(first) = device(DeviceKind::Metal(0)) else {
        return;
    };
    let second = device(DeviceKind::Metal(0)).unwrap();
    assert!(first.same_device(&second));
    let file = crate::testdata::dir("weights").join("tiny.safetensors");
    let opts = |d: &Device| crate::weights::LoadOptions {
        device: d.clone(),
        dtype: Some(candle_core::DType::F32),
        ..Default::default()
    };
    let one = crate::weights::load(std::slice::from_ref(&file), &opts(&first)).unwrap();
    let two = crate::weights::load(std::slice::from_ref(&file), &opts(&second)).unwrap();
    assert!(one.same_load(&two));
    let x = candle_core::Tensor::ones((1, 3), candle_core::DType::F32, &second).unwrap();
    let w = two.get("model.layers.0.weight").unwrap();
    let y = x.matmul(&w.t().unwrap()).unwrap();
    assert_eq!(y.dims(), [1, 2]);
}
