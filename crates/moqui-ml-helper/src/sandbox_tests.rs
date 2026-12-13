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

//! What the sandbox lets the helper reach: its configure's directories and its own executable, never the executable's
//! directory (in a deploy, the runtime) nor all of `/etc`, `/opt`, `/proc` or `/sys`.

use std::path::{Path, PathBuf};

use moqui_ml_proto::message::Configure;
use moqui_ml_proto::types::{EngineConfig, TensorEngine};

use moqui_ml_meta::device::BuiltWith;

use super::{reach, reach_built};

fn scratch(name: &str) -> PathBuf {
    let dir = std::env::temp_dir().join(format!("moqui-ml-sandbox-{name}-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&dir);
    for sub in ["models", "lib", "scripts", "bin"] {
        std::fs::create_dir_all(dir.join(sub)).unwrap();
    }
    std::fs::write(dir.join("bin/moqui-ml-helper"), "").unwrap();
    std::fs::write(dir.join("bin/.env"), "moqui_conf__secret=x").unwrap();
    dir.canonicalize().unwrap()
}

fn configure(dir: &Path, engine: TensorEngine) -> Configure {
    let mut configure = Configure::of(EngineConfig {
        models_location: dir.join("models"),
        engine,
        ..EngineConfig::default()
    });
    configure.lib_roots = vec![dir.join("lib")];
    configure.script_roots = vec![dir.join("scripts")];
    configure.kernel_cache = Some(dir.join("models/.kernels"));
    configure.spill = Some(dir.join("tmp/ml-helper"));
    configure
}

#[test]
fn the_helper_reads_its_own_executable_never_the_directory_it_is_in() {
    let dir = scratch("exe");
    let exe = dir.join("bin/moqui-ml-helper");
    let reach = reach(&configure(&dir, TensorEngine::Candle), Some(&exe));
    assert!(reach.data.contains(&exe), "{:?}", reach.data);
    let every: Vec<&PathBuf> = [&reach.data, &reach.system, &reach.write, &reach.devices]
        .into_iter()
        .flatten()
        .collect();
    let bin = dir.join("bin");
    for path in &every {
        // nothing at or above the executable's directory, so its .env is out of reach
        assert!(!bin.starts_with(path), "{} reaches {}", path.display(), bin.display());
    }
    for broad in ["/", "/etc", "/opt", "/home", "/proc", "/sys", "/dev", "/tmp"] {
        assert!(
            !every.iter().any(|path| path.as_path() == Path::new(broad)),
            "{broad} is not reached whole"
        );
    }
    assert_eq!(
        reach.data,
        [dir.join("models"), dir.join("lib"), dir.join("scripts"), exe],
        "the configure's directories and the executable, in order"
    );
    // a candle helper writes only its spill directory, and its kernel cache with candle's Vulkan (its pipelines)
    if moqui_ml::device::built_with().candle_vulkan() {
        assert_eq!(reach.write, [dir.join("models/.kernels"), dir.join("tmp/ml-helper")]);
    } else {
        assert_eq!(reach.write, [dir.join("tmp/ml-helper")]);
    }
    let _ = std::fs::remove_dir_all(&dir);
}

/// A catalog model's own files location (`LlmLocalModel.filesLocation`) is read beside the store and
/// `ml@model-roots`, after them, read only; one that is not there (a disk not mounted), or no longer resolves to
/// itself, is left out.
#[test]
fn a_models_own_files_location_is_read_beside_the_store() {
    let dir = scratch("own");
    std::fs::create_dir_all(dir.join("disk/qwen4")).unwrap();
    std::fs::create_dir_all(dir.join("roots")).unwrap();
    let mut configure = configure(&dir, TensorEngine::Candle);
    configure.engine.model_roots = vec![dir.join("roots")];
    configure.files_locations = vec![dir.join("disk/qwen4"), dir.join("disk/not-mounted")];
    let reach = reach(&configure, None);
    assert_eq!(
        reach.data,
        [
            dir.join("models"),
            dir.join("roots"),
            dir.join("disk/qwen4"),
            dir.join("lib"),
            dir.join("scripts")
        ],
        "the store, ml@model-roots, the files locations there are, then the scripts"
    );
    assert!(
        reach.write.iter().all(|path| !path.starts_with(dir.join("disk"))),
        "read only"
    );
    // one that does not resolve to itself (a link put in its place) is left out
    #[cfg(unix)]
    {
        std::os::unix::fs::symlink(dir.join("disk/qwen4"), dir.join("disk/linked")).unwrap();
        configure.files_locations = vec![dir.join("disk/linked")];
        assert!(!super::reach(&configure, None).data.contains(&dir.join("disk/linked")));
    }
    let _ = std::fs::remove_dir_all(&dir);
}

#[test]
fn a_burn_helper_also_writes_its_kernel_cache_and_the_system_reach_is_narrow() {
    let dir = scratch("burn");
    let reach = reach(&configure(&dir, TensorEngine::Burn), None);
    assert_eq!(reach.write, [dir.join("models/.kernels"), dir.join("tmp/ml-helper")]);
    assert!(dir.join("models/.kernels").is_dir(), "made first");
    for path in &reach.system {
        let allowed = ["/usr", "/lib", "/etc/", "/proc/", "/sys/"];
        let text = path.display().to_string();
        assert!(
            allowed.iter().any(|prefix| text.starts_with(prefix)),
            "{text} is a system path of the list"
        );
        // never another process's /proc entry: /proc/self is the helper's own
        if let Some(rest) = text.strip_prefix("/proc/") {
            assert!(!rest.starts_with(|c: char| c.is_ascii_digit()), "{text}");
        }
    }
    for path in &reach.devices {
        assert!(path.starts_with("/dev/"), "{}", path.display());
        assert_ne!(path, Path::new("/dev/shm"));
    }
    let _ = std::fs::remove_dir_all(&dir);
}

/// With `ml@engine` `auto` (plans/archive/ML-Helper.md H7) the configure says candle with `per_device`, and a Vulkan
/// helper's GPU sessions still run on Burn: it writes its kernel cache; a helper with no Burn GPU backend does not,
/// unless it has candle's Vulkan, whose pipeline cache is kept there.
#[test]
fn an_auto_helper_with_a_burn_gpu_writes_its_kernel_cache() {
    let dir = scratch("auto");
    let mut auto = configure(&dir, TensorEngine::Candle);
    auto.engine.per_device = true;
    let vulkan = BuiltWith::from_names(&["cpu", "burn", "burn-vulkan"]);
    let candle_cuda = BuiltWith::from_names(&["cpu", "cuda"]);
    assert_eq!(
        reach_built(&auto, None, &vulkan).write,
        [dir.join("models/.kernels"), dir.join("tmp/ml-helper")]
    );
    assert_eq!(
        reach_built(&auto, None, &candle_cuda).write,
        [dir.join("tmp/ml-helper")]
    );
    // ml@engine candle on the Vulkan helper: every session on candle, no Burn kernel compiled
    let candle = configure(&dir, TensorEngine::Candle);
    let _ = std::fs::remove_dir_all(dir.join("models/.kernels"));
    assert_eq!(reach_built(&candle, None, &vulkan).write, [dir.join("tmp/ml-helper")]);
    // candle's Vulkan keeps its pipeline cache there: written with ml@engine candle or auto
    let candle_vulkan = BuiltWith::from_names(&["cpu", "vulkan"]);
    let kept = [dir.join("models/.kernels"), dir.join("tmp/ml-helper")];
    assert_eq!(reach_built(&candle, None, &candle_vulkan).write, kept);
    assert_eq!(reach_built(&auto, None, &candle_vulkan).write, kept);
    let _ = std::fs::remove_dir_all(&dir);
}
