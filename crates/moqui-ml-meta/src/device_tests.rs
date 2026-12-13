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
    assert_eq!(DeviceKind::parse("vulkan:1").unwrap(), DeviceKind::Vulkan(1));
    assert!(DeviceKind::parse("opencl").is_err());
    let bad = DeviceKind::parse("cuda:x").unwrap_err();
    assert_eq!(bad.to_string(), "device: bad device ordinal in 'cuda:x'");
}

#[test]
fn a_device_name_reads_back_and_crosses_as_its_name() {
    for kind in [
        DeviceKind::Cpu,
        DeviceKind::Metal(1),
        DeviceKind::Cuda(0),
        DeviceKind::Vulkan(2),
        DeviceKind::Auto,
    ] {
        assert_eq!(DeviceKind::parse(&kind.name()).unwrap(), kind);
        let json = serde_json::to_string(&kind).unwrap();
        assert_eq!(json, format!("\"{}\"", kind.name()));
        assert_eq!(serde_json::from_str::<DeviceKind>(&json).unwrap(), kind);
    }
    assert!(serde_json::from_str::<DeviceKind>("\"opencl\"").is_err());
}

#[test]
fn built_with_names_read_back() {
    let built = BuiltWith {
        cpu: true,
        metal: false,
        cuda: true,
        vulkan: true,
        accelerate: false,
        burn: true,
        burn_cuda: false,
        burn_vulkan: true,
        burn_metal: false,
    };
    assert_eq!(built.names(), ["cpu", "cuda", "vulkan", "burn", "burn-vulkan"]);
    assert_eq!(BuiltWith::from_names(&built.names()), built);
    assert_eq!(BuiltWith::from_names(&["cpu", "tpu"]).names(), ["cpu"]);
}
