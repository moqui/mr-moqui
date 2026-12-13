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

//! Burn's kernel cache under the models location (plans/ML-Burn-Engine.md §2, Kernel cache): an engine on Burn with
//! an absolute models location keeps CubeCL's compiled kernels and autotune results in its `.kernels`. A binary of its
//! own, as the cache's directory is the process's. Runs where a Burn GPU backend is built and its GPU is here
//! (`MOQUI_ML_TEST_DEVICE`, `metal` by default on macOS, else `vulkan`); passes saying so otherwise.

#![cfg(any(feature = "burn-cuda", feature = "burn-vulkan", feature = "burn-metal"))]

use moqui_ml::device::{device, DeviceKind, Engine as TensorEngine};
use moqui_ml::session::{Engine, EngineConfig, EngineHooks};
use moqui_ml::tensor::{DType, Tensor};

#[test]
fn a_burn_engine_keeps_its_kernels_under_the_models_location() {
    let models = std::env::temp_dir().join(format!("moqui-ml-kernels-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&models);
    std::fs::create_dir_all(&models).unwrap();
    let engine = Engine::new(
        EngineConfig {
            models_location: models.clone(),
            engine: TensorEngine::Burn,
            idle_unload_minutes: 0,
            ..EngineConfig::default()
        },
        EngineHooks::default(),
    );
    let fallback = if cfg!(target_os = "macos") { "metal" } else { "vulkan" };
    let name = std::env::var("MOQUI_ML_TEST_DEVICE").unwrap_or_else(|_| fallback.to_string());
    let gpu = match device(TensorEngine::Burn, DeviceKind::parse(&name).unwrap()) {
        Ok(gpu) if !gpu.is_cpu() => gpu,
        _ => {
            eprintln!("no Burn GPU '{name}' here: the kernel cache is not checked");
            return;
        }
    };
    let x = Tensor::ones((64, 64), DType::F32, &gpu).unwrap();
    let y = x.matmul(&x).unwrap().exp().unwrap().sum_all().unwrap();
    assert!(y.to_scalar::<f32>().unwrap().is_finite());
    gpu.synchronize().unwrap();
    let kernels = models.join(".kernels");
    let files: Vec<_> = std::fs::read_dir(&kernels)
        .map(|d| d.filter_map(Result::ok).map(|e| e.file_name()).collect())
        .unwrap_or_default();
    assert!(!files.is_empty(), "nothing cached under {}", kernels.display());
    engine.shutdown();
    let _ = std::fs::remove_dir_all(&models);
}
