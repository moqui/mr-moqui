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
use moqui_ml_proto::types::EngineConfig;

use moqui_ml_meta::device::BuiltWith;

use super::{reach, reach_built};
use moqui_helper::confine::how_held;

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

fn configure(dir: &Path) -> Configure {
    let mut configure = Configure::of(EngineConfig {
        models_location: dir.join("models"),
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
    let reach = reach(&configure(&dir), Some(&exe));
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
    if moqui_ml::device::built_with().vulkan {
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
    let mut configure = configure(&dir);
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
fn a_vulkan_helper_also_writes_its_kernel_cache_and_the_system_reach_is_narrow() {
    let dir = scratch("vulkan");
    let reach = reach_built(&configure(&dir), None, &BuiltWith::from_names(&["cpu", "vulkan"]));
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

/// The kernel cache holds candle's Vulkan pipeline cache and probe, which a helper with Vulkan writes, and what CUDA's driver
/// compiles in a directory of its own, the one a helper with CUDA writes; another writes nothing there.
#[test]
fn a_helper_writes_its_own_part_of_the_kernel_cache() {
    let dir = scratch("kernels");
    let configure = configure(&dir);
    let cuda = BuiltWith::from_names(&["cpu", "cuda"]);
    let drivers = [dir.join("models/.kernels/cuda"), dir.join("tmp/ml-helper")];
    assert_eq!(reach_built(&configure, None, &cuda).write, drivers);
    let cpu = BuiltWith::from_names(&["cpu"]);
    assert_eq!(reach_built(&configure, None, &cpu).write, [dir.join("tmp/ml-helper")]);
    let vulkan = BuiltWith::from_names(&["cpu", "vulkan"]);
    let kept = [dir.join("models/.kernels"), dir.join("tmp/ml-helper")];
    assert_eq!(reach_built(&configure, None, &vulkan).write, kept);
    let _ = std::fs::remove_dir_all(&dir);
}

/// Whether every thread is held is the kernel's own answer, and is said.
#[test]
fn it_says_which_threads_are_held() {
    assert!(how_held(Some(true), true).contains("on every thread"));
    assert!(how_held(Some(false), true).contains("on every thread"));
    for full in [true, false] {
        let said = how_held(Some(full), false);
        assert!(
            said.starts_with("partly") && said.contains("the engine's threads only"),
            "{said}"
        );
    }
    assert_eq!(how_held(None, false), "not supported by this kernel");
}

/// Asked of a process of its own, since it is the process that changes.
#[cfg(unix)]
#[test]
fn a_helper_leaves_no_core_and_is_closed_to_others() {
    const CHILD: &str = "MOQUI_ML_HELPER_TEST_CLOSED";
    if std::env::var_os(CHILD).is_some() {
        println!("set {:?}", super::no_core_dumps());
        let core = rustix::process::getrlimit(rustix::process::Resource::Core);
        println!("core {:?}", core.current);
        #[cfg(target_os = "linux")]
        println!("is {:?}", rustix::process::dumpable_behavior().unwrap());
        return;
    }
    let output = std::process::Command::new(std::env::current_exe().unwrap())
        .args([
            "--exact",
            "sandbox::tests::a_helper_leaves_no_core_and_is_closed_to_others",
            "--nocapture",
        ])
        .env(CHILD, "1")
        .output()
        .unwrap();
    let said = String::from_utf8(output.stdout).unwrap();
    assert!(said.contains("set Ok(())") && said.contains("core Some(0)"), "{said}");
    assert!(!cfg!(target_os = "linux") || said.contains("is NotDumpable"), "{said}");
}
