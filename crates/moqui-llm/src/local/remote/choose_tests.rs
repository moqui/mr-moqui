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

//! Which helper `ml@helper` names: a name found beside the server's executable first, a path as it is, and the GPU
//! helpers `auto` tries for each tensor engine.

use super::*;

#[test]
fn a_named_helper_is_looked_for_beside_the_servers_executable_first() {
    let dir = std::env::temp_dir().join(format!("moqui-ml-choose-{}", std::process::id()));
    std::fs::create_dir_all(&dir).unwrap();
    let exe = dir.join("moqui");
    let beside = dir.join(format!("{CUDA_HELPER}{}", std::env::consts::EXE_SUFFIX));
    std::fs::write(&beside, "").unwrap();
    assert_eq!(named(CUDA_HELPER, Some(&exe)), beside.to_string_lossy());
    // not beside it: the name, which the spawn looks up on the PATH
    assert_eq!(named(VULKAN_HELPER, Some(&exe)), VULKAN_HELPER);
    // a path as it is
    let path = dir.join("elsewhere").join(CPU_HELPER).display().to_string();
    assert_eq!(named(&path, Some(&exe)), path);
    let _ = std::fs::remove_dir_all(&dir);
}

/// plans/archive/ML-Helper.md H7: with `ml@engine` `auto` the Vulkan helper is tried too (its CPU sessions are
/// candle's), for a discrete GPU; with `candle` it is not (its GPU would go unused).
#[test]
fn auto_tries_the_vulkan_helper_for_auto_and_burn() {
    let names = |engine, per_device| {
        candidates(EngineChoice { engine, per_device })
            .iter()
            .map(|(name, _)| *name)
            .collect::<Vec<_>>()
    };
    assert_eq!(names(TensorEngine::Candle, true), [CUDA_HELPER, VULKAN_HELPER]);
    assert_eq!(names(TensorEngine::Candle, false), [CUDA_HELPER]);
    assert_eq!(names(TensorEngine::Burn, false), [CUDA_HELPER, VULKAN_HELPER]);
    let hello = |integrated| {
        let mut hello = Hello::new("1", TensorEngine::Burn);
        hello.devices.push(moqui_ml_proto::message::DeviceInfo {
            kind: DeviceKind::Vulkan(0).into(),
            name: "a GPU".to_string(),
            total_bytes: None,
            free_bytes: None,
            bf16: None,
            integrated,
        });
        hello
    };
    let vulkan = DeviceKind::Vulkan(0);
    assert!(has_gpu(&hello(Some(false)), vulkan, true));
    assert!(!has_gpu(&hello(Some(true)), vulkan, true));
    assert!(!has_gpu(&hello(None), vulkan, true));
    assert!(has_gpu(&hello(Some(true)), vulkan, false));
    assert!(!has_gpu(&hello(Some(false)), DeviceKind::Cuda(0), true));
}

/// plans/archive/ML-Helper.md H7: which GPU helper `auto` takes by its hello. With `ml@engine` `auto`, a Vulkan helper
/// of a discrete GPU that runs each session on its device's engine; not one from before (protocol version 1), which
/// would run every session on candle; an older CUDA helper, candle's, still. With `candle` or `burn`, a helper of that
/// engine.
#[test]
fn auto_takes_a_helper_by_its_hello() {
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
    assert_eq!(
        passed_over(&hello(TensorEngine::Burn, vulkan, current), vulkan, auto),
        None
    );
    let older = passed_over(&hello(TensorEngine::Burn, vulkan, (1, 1)), vulkan, auto);
    assert!(
        older.as_deref().is_some_and(|why| why.contains("older build")),
        "{older:?}"
    );
    assert_eq!(
        passed_over(&hello(TensorEngine::Candle, cuda, (1, 1)), cuda, auto),
        None
    );
    assert_eq!(
        passed_over(&hello(TensorEngine::Burn, vulkan, (1, 1)), vulkan, burn),
        None
    );
    assert!(passed_over(&hello(TensorEngine::Burn, vulkan, current), vulkan, candle).is_some());
    assert!(passed_over(&hello(TensorEngine::Candle, cuda, current), vulkan, auto).is_some());
}
