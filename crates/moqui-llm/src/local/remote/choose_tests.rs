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

//! Which helper `ml@helper` names: a name found beside the server's executable first, a path as it is, and when
//! `auto` takes the CUDA helper over the default one.

use super::*;
use moqui_ml_proto::types::TensorEngine;

#[test]
fn a_named_helper_is_looked_for_beside_the_servers_executable_first() {
    let dir = std::env::temp_dir().join(format!("moqui-ml-choose-{}", std::process::id()));
    std::fs::create_dir_all(&dir).unwrap();
    let exe = dir.join("moqui");
    let beside = dir.join(format!("{CUDA_HELPER}{}", std::env::consts::EXE_SUFFIX));
    std::fs::write(&beside, "").unwrap();
    assert_eq!(named(CUDA_HELPER, Some(&exe)), beside.to_string_lossy());
    // not beside it: the name, which the spawn looks up on the PATH
    assert_eq!(named("moqui-ml-helper-vulkan", Some(&exe)), "moqui-ml-helper-vulkan");
    // a path as it is
    let path = dir.join("elsewhere").join(CPU_HELPER).display().to_string();
    assert_eq!(named(&path, Some(&exe)), path);
    let _ = std::fs::remove_dir_all(&dir);
}

/// plans/archive/ML-Helper.md H7, plans/Candle-Vulkan.md V6: `auto` takes the CUDA helper by its hello, else the
/// default helper (whose own auto weighs its Vulkan GPUs). With `ml@engine` `auto`, a CUDA helper that reports a CUDA
/// GPU, of an older build (protocol version 1, every session on candle) too; with `candle` or `burn`, one of that
/// engine. A hello with only a Vulkan GPU (a Burn Vulkan build named by hand) is not a CUDA helper's.
#[test]
fn auto_takes_the_cuda_helper_by_its_hello() {
    let hello = |engine: TensorEngine, kind: DeviceKind, protocol: (u32, u32)| {
        let mut hello = Hello::new("1", engine);
        hello.protocol = protocol;
        hello.devices.push(moqui_ml_proto::message::DeviceInfo {
            kind: kind.into(),
            name: "a GPU".to_string(),
            total_bytes: None,
            free_bytes: None,
            bf16: None,
            integrated: matches!(kind, DeviceKind::Vulkan(_)).then_some(false),
            beats_cpu: None,
        });
        hello
    };
    let (vulkan, cuda) = (DeviceKind::Vulkan(0), DeviceKind::Cuda(0));
    let auto = EngineChoice {
        engine: TensorEngine::Candle,
        per_device: true,
    };
    let candle = EngineChoice {
        engine: TensorEngine::Candle,
        per_device: false,
    };
    let burn = EngineChoice {
        engine: TensorEngine::Burn,
        per_device: false,
    };
    let current = moqui_ml_proto::PROTOCOL;
    for choice in [auto, candle] {
        assert_eq!(passed_over(&hello(TensorEngine::Candle, cuda, current), choice), None);
    }
    assert_eq!(passed_over(&hello(TensorEngine::Candle, cuda, (1, 1)), auto), None);
    let candles = passed_over(&hello(TensorEngine::Candle, cuda, current), burn);
    assert!(
        candles.as_deref().is_some_and(|why| why.contains("ml@engine is burn")),
        "{candles:?}"
    );
    assert_eq!(passed_over(&hello(TensorEngine::Burn, cuda, current), burn), None);
    let no_cuda = passed_over(&hello(TensorEngine::Candle, vulkan, current), auto);
    assert_eq!(no_cuda.as_deref(), Some("found no working CUDA GPU"));
    let older_burn = passed_over(&hello(TensorEngine::Burn, cuda, (1, 1)), auto);
    assert!(
        older_burn.as_deref().is_some_and(|why| why.contains("older build")),
        "{older_burn:?}"
    );
}
