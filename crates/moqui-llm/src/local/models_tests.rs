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

//! The `ml` settings, the components' catalogs and scripts, and the download's refusals that need no network.

use std::path::{Path, PathBuf};

use super::*;

struct Scratch(PathBuf);

impl Scratch {
    fn new(name: &str) -> Scratch {
        let nanos = std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .map_or(0, |since| since.as_nanos());
        let dir = std::env::temp_dir().join(format!("moqui-llm-models-{name}-{}-{nanos}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        Scratch(dir)
    }

    fn write(&self, path: &str, text: &str) -> PathBuf {
        let file = self.0.join(path);
        std::fs::create_dir_all(file.parent().unwrap()).unwrap();
        std::fs::write(&file, text).unwrap();
        file
    }
}

impl Drop for Scratch {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(&self.0);
    }
}

fn entry(id: &str, script: &str) -> String {
    format!(
        r#"{{"id": "{id}", "mode": "classify", "script": "{script}", "files": [{{"path": "config.json",
        "url": "https://models.example/config.json", "sha256": "{}", "size": 10}}],
        "licence": {{"code": "MIT", "weights": "MIT"}}, "attribution": "Test"}}"#,
        "0".repeat(64)
    )
}

#[test]
fn settings_read_their_defaults_paths_and_bad_values() {
    let runtime = Path::new("/srv/moqui/runtime");
    let defaults = MlSettings::read(runtime, |_| String::new());
    assert!(defaults.enabled);
    assert_eq!(defaults.models_location, runtime.join("models"));
    assert!(defaults.model_roots.is_empty());
    assert_eq!(defaults.download, DownloadPolicy::Ask);
    assert_eq!(
        (defaults.threads, defaults.max_concurrent, defaults.max_memory_mb),
        (0, 4, 0)
    );
    assert_eq!(defaults.idle_unload_minutes, 30);
    assert_eq!(defaults.device, DeviceKind::Auto);
    assert_eq!(defaults.engine, moqui_ml_proto::types::TensorEngine::Candle);
    assert!(
        defaults.per_device,
        "ml@engine auto: each session on its device's engine"
    );
    assert!(defaults.engine_config().per_device);
    assert_eq!(defaults.isolation, Isolation::InProcess);
    // the helper (plans/archive/ML-Helper.md §2.1): auto, stopped 30 minutes after its last session and call
    assert_eq!(defaults.helper, "auto");
    assert_eq!(
        defaults.helper_idle_exit(),
        Some(std::time::Duration::from_secs(30 * 60))
    );
    assert_eq!(defaults.spill, runtime.join("tmp/ml-helper"));

    let set = MlSettings::read(runtime, |name| {
        match name {
            "enabled" => "false",
            "models-location" => "/data/models",
            "model-roots" => "shared, /mnt/models ,",
            "download" => "auto",
            "threads" => "6",
            "max-concurrent" => "0",
            "max-memory-mb" => "8192",
            "idle-unload-minutes" => "lots",
            "engine" => "Burn",
            "device" => "metal",
            "isolation" => "elsewhere",
            "helper" => "/opt/moqui/moqui-ml-helper-cuda",
            "helper-idle-exit-minutes" => "0",
            _ => "",
        }
        .to_string()
    });
    assert!(!set.enabled);
    assert_eq!(set.models_location, PathBuf::from("/data/models"));
    assert_eq!(set.model_roots, [runtime.join("shared"), PathBuf::from("/mnt/models")]);
    assert_eq!((set.download, set.download_name()), (DownloadPolicy::Auto, "auto"));
    assert_eq!((set.threads, set.max_concurrent, set.max_memory_mb), (6, 1, 8192));
    assert_eq!(set.idle_unload_minutes, 30, "a value that does not read is its default");
    assert_eq!(set.device, DeviceKind::Metal(0));
    assert_eq!(set.engine, moqui_ml_proto::types::TensorEngine::Burn);
    assert_eq!(set.engine_config().engine, moqui_ml_proto::types::TensorEngine::Burn);
    assert!(
        !set.per_device && !set.engine_config().per_device,
        "burn named: every session on it"
    );
    let unknown = MlSettings::read(runtime, |name| {
        if name == "engine" {
            "tensorflow".into()
        } else {
            String::new()
        }
    });
    assert_eq!(
        unknown.engine,
        moqui_ml_proto::types::TensorEngine::Candle,
        "an engine that does not read is auto"
    );
    assert!(unknown.per_device);
    assert_eq!(set.isolation, Isolation::InProcess);
    assert_eq!(set.helper, "/opt/moqui/moqui-ml-helper-cuda");
    assert_eq!(set.helper_idle_exit(), None, "0: the helper never exits idle");
    let config = set.engine_config();
    assert_eq!((config.max_memory_mb, config.download), (8192, DownloadPolicy::Auto));
    assert_eq!(set.store().location(), Path::new("/data/models"));
}

#[test]
fn catalogs_merge_framework_first_and_a_bad_file_or_entry_is_skipped() {
    let scratch = Scratch::new("catalogs");
    let fw = scratch.0.join("fw");
    scratch.write(
        "fw/ml/catalog.json",
        &format!(
            r#"{{"models": [{}, {}]}}"#,
            entry("shared-id", "component://framework/ml/a.js"),
            entry("fw-only", "component://framework/ml/a.js")
        ),
    );
    scratch.write(
        "app/ml/catalog.json",
        &format!(
            r#"{{"models": [{}, {}, {{"id": "Bad Id"}}]}}"#,
            entry("shared-id", "component://app/ml/b.js"),
            entry("app-only", "component://app/ml/b.js")
        ),
    );
    scratch.write("broken/ml/catalog.json", "{ not json");
    scratch.write("nocat/component.xml", "<component/>");
    let components = [
        ("app".to_string(), scratch.0.join("app")),
        ("broken".to_string(), scratch.0.join("broken")),
        ("nocat".to_string(), scratch.0.join("nocat")),
        // the framework again, as the factory's list has it: once
        ("framework".to_string(), fw.clone()),
    ];
    let sources = Sources::new(&fw, &components, scratch.0.join("tmp"));
    assert_eq!(sources.components().len(), 4);
    let catalog = sources.catalog();
    let ids: Vec<&str> = catalog.models.iter().map(|model| model.id.as_str()).collect();
    assert_eq!(ids, ["shared-id", "fw-only", "app-only"]);
    assert_eq!(
        catalog.get("shared-id").unwrap().script,
        "component://framework/ml/a.js",
        "the framework's wins"
    );
    assert_eq!(catalog.problems.len(), 2, "{:?}", catalog.problems);
    assert_eq!(
        sources.lib_roots(),
        [fw.join("ml"), scratch.0.join("app/ml"), scratch.0.join("broken/ml")]
    );
}

#[test]
fn a_script_location_is_a_file_of_a_loaded_component_and_nothing_else() {
    let scratch = Scratch::new("scripts");
    let fw = scratch.0.join("fw");
    let script = scratch.write("fw/ml/embed.js", ";({})");
    scratch.write("app/ml/lib/x.js", "({})");
    let sources = Sources::new(
        &fw,
        &[("app".to_string(), scratch.0.join("app"))],
        scratch.0.join("tmp"),
    );
    assert_eq!(sources.script("component://framework/ml/embed.js").unwrap(), script);
    assert_eq!(
        sources.script("component://app/ml/lib/x.js").unwrap(),
        scratch.0.join("app/ml/lib/x.js")
    );
    for (location, why) in [
        ("file:///etc/passwd", "not a component:// location"),
        ("component://framework", "names no file"),
        ("component://framework/../secret.js", "the script"),
        ("component://other/ml/a.js", "which is not loaded"),
        ("component://framework/ml/missing.js", "is not there"),
    ] {
        let error = sources.script(location).unwrap_err();
        assert!(error.contains(why), "{location}: {error}");
    }
}

#[test]
fn a_download_is_https_only_and_a_redirect_is_resolved_against_its_url() {
    struct Nothing;
    impl Sink for Nothing {
        fn begin(&mut self, _from: u64) -> std::io::Result<()> {
            Ok(())
        }
        fn write(&mut self, _bytes: &[u8]) -> std::io::Result<()> {
            Ok(())
        }
    }
    let refused = HttpFetch::default()
        .get("http://models.example/a.json", 0, &mut Nothing)
        .unwrap_err();
    assert!(refused.contains("is not https"), "{refused}");
    assert_eq!(
        joined(
            "https://huggingface.co/Qwen/x/resolve/abc/model.safetensors",
            "https://cdn.example/f?sig=1"
        )
        .unwrap(),
        "https://cdn.example/f?sig=1"
    );
    assert_eq!(
        joined(
            "https://huggingface.co/Qwen/x/resolve/abc/model.safetensors",
            "/api/blob/1"
        )
        .unwrap(),
        "https://huggingface.co/api/blob/1"
    );
}

#[test]
fn a_setting_that_does_not_read_fails_closed() {
    let runtime = Path::new("/srv/moqui/runtime");
    let read = |pairs: &'static [(&'static str, &'static str)]| {
        MlSettings::read(runtime, move |name| {
            pairs
                .iter()
                .find(|(key, _)| *key == name)
                .map_or_else(String::new, |(_, value)| (*value).to_string())
        })
    };
    let bad = read(&[
        ("enabled", "maybe"),
        ("download", "sometimes"),
        ("isolation", "elsewhere"),
    ]);
    assert!(!bad.enabled, "an enabled that is not a boolean is off");
    assert_eq!(bad.download, DownloadPolicy::Never);
    assert!(
        bad.refusal.as_deref().is_some_and(|why| why.contains("\"elsewhere\"")),
        "{:?}",
        bad.refusal
    );
    for (text, on) in [
        ("true", true),
        ("Y", true),
        ("yes", true),
        ("FALSE", false),
        ("N", false),
    ] {
        let pairs: &'static [(&'static str, &'static str)] = Box::leak(Box::new([("enabled", text)]));
        assert_eq!(read(pairs).enabled, on, "{text}");
    }
    assert!(read(&[]).refusal.is_none());
}

#[test]
fn a_download_stops_when_its_flag_is_set_or_no_byte_comes_and_a_resumed_range_is_checked() {
    let stop = Arc::new(AtomicBool::new(false));
    let last = Arc::new(Mutex::new(Instant::now()));
    let abort = download_abort(Some(Arc::clone(&stop)), Duration::from_millis(50), Arc::clone(&last));
    assert!(!abort.is_aborted());
    stop.store(true, Ordering::SeqCst);
    assert!(abort.is_aborted(), "the engine stopped");
    let stalled = download_abort(None, Duration::from_millis(50), Arc::clone(&last));
    std::thread::sleep(Duration::from_millis(80));
    assert!(stalled.is_aborted(), "no byte for the stall time");
    *last.lock().unwrap() = Instant::now();
    assert!(!stalled.is_aborted(), "a byte came");

    let headers = |value: &str| vec![("Content-Range".to_string(), value.to_string())];
    assert_eq!(range_start(&headers("bytes 1000-1999/2000")), Some(1000));
    assert_eq!(range_start(&headers("bytes */2000")), None);
    assert_eq!(range_start(&[]), None);
}

/// A catalog model's own files location widens what the sandboxed helper reads: an absolute path to a directory there
/// is, resolved, and never the runtime (or above it, or in it outside the models location); the scratch directory is
/// let past [`denied`], which has its own test.
#[test]
fn a_files_location_is_an_existing_directory_outside_the_system_and_the_runtime() {
    let scratch = Scratch::new("files-location");
    allow_test_root(&scratch.0);
    let runtime = scratch.0.join("runtime");
    let models = runtime.join("models");
    for dir in ["runtime/models/qwen4", "runtime/conf", "disk/qwen4"] {
        std::fs::create_dir_all(scratch.0.join(dir)).unwrap();
    }
    scratch.write("disk/file.gguf", "x");
    let check = |text: &str| check_files_location(text, &runtime, &models);
    let real = |path: &str| scratch.0.join(path).canonicalize().unwrap();
    let disk = scratch.0.join("disk/qwen4");
    assert_eq!(check(&format!(" {} ", disk.display())), Ok(real("disk/qwen4")));
    assert_eq!(
        check(&models.join("qwen4").display().to_string()),
        Ok(real("runtime/models/qwen4"))
    );
    let refused = |text: &str, why: &str| {
        let error = check(text).expect_err(text);
        assert!(error.contains(why), "{text}: {error}");
    };
    refused("disk/qwen4", "not an absolute path");
    refused(&scratch.0.join("disk/gone").display().to_string(), "is not there");
    refused(
        &scratch.0.join("disk/file.gguf").display().to_string(),
        "not a directory",
    );
    refused("/", "whole file system");
    for system in ["/etc", "/usr", "/usr/share", "/proc", "/sys", "/dev"] {
        if Path::new(system).is_dir() {
            refused(system, "system's");
        }
    }
    refused(&runtime.display().to_string(), "runtime directory");
    refused(&runtime.join("conf").display().to_string(), "runtime directory");
    refused(&scratch.0.display().to_string(), "runtime directory");
    #[cfg(unix)]
    {
        // a link is followed: to the system it is refused, elsewhere it is its target
        std::os::unix::fs::symlink("/etc", scratch.0.join("etc-link")).unwrap();
        refused(&scratch.0.join("etc-link").display().to_string(), "/etc");
        std::os::unix::fs::symlink(&disk, scratch.0.join("disk-link")).unwrap();
        assert_eq!(
            check(&scratch.0.join("disk-link").display().to_string()),
            Ok(real("disk/qwen4"))
        );
        std::os::unix::fs::symlink(runtime.join("conf"), scratch.0.join("disk/conf-link")).unwrap();
        refused(
            &scratch.0.join("disk/conf-link").display().to_string(),
            "runtime directory",
        );
    }
}

/// What a files location may never be, the directory resolved: `/`, in or above a system, temporary or shared tree (of
/// `/var` only its system trees: an ostree system's `/var/home` and `/var/mnt` hold the homes and disks), a system
/// library directory (only those: `/library` is not one), the homes' directory or a user's home itself, a hidden
/// directory of any user's home or a macOS user's Library, the server user's home elsewhere or above it, or a hidden
/// directory of it; a directory of its own in a home, or on another disk, may.
#[test]
fn a_files_location_is_never_a_system_temporary_or_hidden_home_directory() {
    let home = Path::new("/opt/moqui");
    // an ostree system's: /home, /mnt and /srv lead into /var (not /opt here)
    let ostree = |name: &str| matches!(name, "home" | "mnt" | "srv");
    let denied = |path: &str| denied_with(Path::new(path), Some(home), &ostree);
    for (path, why) in [
        ("/", "whole file system"),
        ("/etc/models", "/etc"),
        ("/var", "/var"),
        ("/var/lib/models", "/var"),
        ("/var/cache/x", "/var"),
        ("/var/crash", "/var"),
        ("/var/www/models", "/var"),
        ("/var/roothome/x", "/var"),
        ("/var/usrlocal/models", "/var"),
        ("/tmp/models", "/tmp"),
        ("/root/models", "/root"),
        ("/usr/local/models", "/usr"),
        ("/private/var/folders/x", "/private/var"),
        ("/System/Volumes", "/System"),
        ("/Library/Models", "/Library"),
        ("/lib", "libraries"),
        ("/lib64/x", "libraries"),
        ("/libx32", "libraries"),
        ("/home", "all the users'"),
        ("/Users", "all the users'"),
        ("/var/home", "all the users'"),
        ("/home/other", "a user's home directory"),
        ("/var/home/other", "a user's home directory"),
        ("/home/other/.ssh", "hidden"),
        ("/home/other/.cache/huggingface/hub", "hidden"),
        ("/home/other/models/.secret", "hidden"),
        ("/var/home/other/.aws", "hidden"),
        ("/home/.ecryptfs/alice", "hidden"),
        ("/home/.ecryptfs/alice/models", "hidden"),
        ("/Users/other/Library/Caches/models", "Library of other"),
        ("/opt", "server user's home directory"),
        ("/opt/moqui", "server user's home directory"),
        ("/opt/moqui/.ssh", "hidden"),
    ] {
        let said = denied(path).unwrap_or_default();
        assert!(said.contains(why), "{path}: {said:?}");
    }
    // elsewhere /var's homes and mounts are none of the system's: /var/opt and the rest stay refused
    for path in [
        "/var/opt/gitlab",
        "/var/home/u/models",
        "/var/mnt/bigdisk",
        "/var/srv/models",
    ] {
        let said = denied_with(Path::new(path), Some(home), &|_| false).unwrap_or_default();
        assert!(said.contains("/var"), "{path}: {said:?}");
    }
    assert!(
        denied("/var/opt/gitlab").is_some_and(|why| why.contains("/var")),
        "/opt does not lead there"
    );
    for path in [
        "/mnt/bigdisk/models/qwen4",
        "/srv/models",
        "/home/other/models",
        "/var/home/other/models",
        "/var/home/u/models",
        "/var/mnt/bigdisk",
        "/var/srv/models",
        "/Users/other/models",
        "/opt/moqui/models",
        "/library",
    ] {
        assert_eq!(denied(path), None, "{path}");
    }
}
