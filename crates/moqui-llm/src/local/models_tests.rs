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
    assert_eq!(defaults.download_endpoint, "https://huggingface.co");
    assert_eq!(defaults.download_text(), "ask", "Hugging Face goes without saying");
    assert_eq!(
        (defaults.threads, defaults.max_concurrent, defaults.max_memory_mb),
        (0, 4, 0)
    );
    assert_eq!(defaults.idle_unload_minutes, 120);
    assert_eq!(defaults.parked_mb, 8192);
    assert!(defaults.map_weights && defaults.engine_config().map_weights);
    assert_eq!(defaults.device, DeviceKind::Auto);
    assert_eq!(
        defaults.engine_config().engine,
        moqui_ml_proto::types::EngineName::Candle
    );
    assert_eq!(defaults.isolation, Isolation::InProcess);
    // the helper (plans/archive/ML-Helper.md §2.1): auto, stopped 30 minutes after its last session and call
    assert_eq!(defaults.helper, "auto");
    assert_eq!(
        defaults.helper_idle_exit(),
        Some(std::time::Duration::from_secs(120 * 60))
    );
    assert_eq!(defaults.spill, runtime.join("tmp/ml-helper"));

    let set = MlSettings::read(runtime, |name| {
        match name {
            "enabled" => "false",
            "models-location" => "/data/models",
            "model-roots" => "shared, /mnt/models ,",
            "download" => "auto",
            "download-endpoint" => " https://proxy.example/api/hf/ ",
            "threads" => "6",
            "max-concurrent" => "0",
            "max-memory-mb" => "8192",
            "idle-unload-minutes" => "lots",
            "call-timeout-seconds" => "900",
            "parked-mb" => "4096",
            "device" => "metal",
            "isolation" => "elsewhere",
            "helper" => "/opt/moqui/moqui-ml-helper-cuda",
            "helper-idle-exit-minutes" => "0",
            "map-weights" => "false",
            _ => "",
        }
        .to_string()
    });
    assert!(!set.enabled);
    assert_eq!(set.models_location, PathBuf::from("/data/models"));
    assert_eq!(set.model_roots, [runtime.join("shared"), PathBuf::from("/mnt/models")]);
    assert_eq!((set.download, set.download_name()), (DownloadPolicy::Auto, "auto"));
    assert_eq!(set.download_endpoint, "https://proxy.example/api/hf");
    assert_eq!(set.download_text(), "auto from https://proxy.example/api/hf");
    assert_eq!((set.threads, set.max_concurrent, set.max_memory_mb), (6, 1, 8192));
    assert_eq!(
        set.idle_unload_minutes, 120,
        "a value that does not read is its default"
    );
    assert_eq!(set.parked_mb, 4096);
    assert_eq!(set.device, DeviceKind::Metal(0));
    assert_eq!(set.isolation, Isolation::InProcess);
    assert_eq!(set.helper, "/opt/moqui/moqui-ml-helper-cuda");
    assert_eq!(set.helper_idle_exit(), None, "0: the helper never exits idle");
    let config = set.engine_config();
    assert_eq!((config.max_memory_mb, config.download), (8192, DownloadPolicy::Auto));
    assert!(!config.map_weights, "ml@map-weights false reaches the engine");
    assert_eq!(config.call_timeout, std::time::Duration::from_secs(900));
    assert_eq!(set.store().location(), Path::new("/data/models"));
}

/// The code's defaults are the shipped conf's.
#[test]
fn the_defaults_are_the_shipped_confs() {
    let path = moqui_core::testing::framework_dir().join("conf/MoquiDefaultConf.xml");
    let conf = moqui_lib::node::MNode::parse_file(path).unwrap();
    let ml = conf.first_named("ml").unwrap();
    for name in [
        "download-endpoint",
        "idle-unload-minutes",
        "call-timeout-seconds",
        "parked-mb",
        "helper-idle-exit-minutes",
    ] {
        assert!(ml.attribute(name).is_some(), "the shipped ml element sets {name}");
    }
    let shipped = MlSettings::read(Path::new("/srv/moqui/runtime"), |name| {
        ml.attribute(name).unwrap_or_default()
    });
    let defaults = MlSettings::read(Path::new("/srv/moqui/runtime"), |_| String::new());
    assert_eq!(
        (
            shipped.download_endpoint,
            shipped.idle_unload_minutes,
            shipped.parked_mb,
            shipped.helper_idle_exit_minutes
        ),
        (
            defaults.download_endpoint,
            defaults.idle_unload_minutes,
            defaults.parked_mb,
            defaults.helper_idle_exit_minutes
        )
    );
}

/// An endpoint that does not read downloads nothing, from Hugging Face neither, and the status line says why; a password
/// in it is in no message.
#[test]
fn a_download_endpoint_that_does_not_read_is_never() {
    let set = |value: &str| {
        MlSettings::read(Path::new("/srv/moqui/runtime"), |name| {
            match name {
                "download" => "auto",
                "download-endpoint" => value,
                _ => "",
            }
            .to_string()
        })
    };
    for value in [
        "mirror.example",
        "mirror.example:8443/hf",
        "http://mirror.example",
        "HTTPS://mirror.example",
        "https://",
        "/",
        "https://mirror.example/hf?token=x",
        "https://mirror.example/#hf",
    ] {
        let ml = set(value);
        assert_eq!(ml.download, DownloadPolicy::Never, "{value}");
        let text = ml.download_text();
        assert!(
            text.starts_with(&format!(
                "never, since ml@download-endpoint ({value:?}) is not https://"
            )),
            "{text}"
        );
    }
    for value in ["https://user:secret@mirror.example/hf", "user:secret@mirror.example"] {
        let ml = set(value);
        assert_eq!(ml.download, DownloadPolicy::Never, "{value}");
        let text = ml.download_text();
        assert!(
            text.starts_with("never, since ml@download-endpoint is not") && !text.contains("secret"),
            "{text}"
        );
    }
    let ml = set("https://[2001:db8::1]:8443/hf//");
    assert_eq!(
        (ml.download, ml.download_refusal.as_deref()),
        (DownloadPolicy::Auto, None)
    );
    assert_eq!(ml.download_endpoint, "https://[2001:db8::1]:8443/hf");
}

/// Every file of the shipped catalogs is asked for at `ml@download-endpoint`.
#[test]
fn the_catalogs_files_are_at_the_download_endpoint() {
    let scratch = Scratch::new("endpoint");
    let sources = Sources::new(&moqui_core::testing::framework_dir(), &[], scratch.0.join("tmp"));
    for (value, starts) in [
        ("", "https://huggingface.co/"),
        ("https://mirror.example/", "https://mirror.example/"),
        ("https://proxy.example/api/hf", "https://proxy.example/api/hf/"),
    ] {
        let ml = MlSettings::read(&scratch.0, |name| {
            if name == "download-endpoint" { value } else { "" }.to_string()
        });
        let catalog = sources.catalog(&ml);
        assert!(!catalog.models.is_empty());
        for file in catalog
            .models
            .iter()
            .flat_map(|model| model.files.iter().chain(&model.vision))
        {
            assert!(file.url.starts_with(starts), "{value:?}: {}", file.url);
        }
    }
}

/// `ml@parked-mb` is the `parked_mb` of each catalog model that offers it and sets none (the UD-Q4_K_XL); an entry's own
/// (the Mac variants' 2048) stays, and a model's row sets its own over either.
#[test]
fn parked_mb_comes_from_the_conf_where_the_catalog_sets_none_and_a_row_wins() {
    let scratch = Scratch::new("parked");
    let sources = Sources::new(&moqui_core::testing::framework_dir(), &[], scratch.0.join("tmp"));
    let ml = MlSettings::read(&scratch.0, |name| {
        if name == "parked-mb" { "4096" } else { "" }.to_string()
    });
    let catalog = sources.catalog(&ml);
    let parked = |id: &str| catalog.get(id).unwrap().settings.get("parked_mb").cloned();
    assert_eq!(parked("qwen4-35b-a3b-ud-q4_k_xl"), Some(serde_json::json!(4096)));
    assert_eq!(parked("qwen4-35b-a3b-ud-iq4_nl"), Some(serde_json::json!(2048)));
    assert_eq!(
        parked("qwen3-1.7b-q8_0"),
        None,
        "a model that does not offer it gets none"
    );
    let row = super::super::rows::LocalModelRow {
        settings: Some(serde_json::json!({"parked_mb": 1024})),
        ..Default::default()
    };
    let entry = catalog.get("qwen4-35b-a3b-ud-q4_k_xl").unwrap();
    assert_eq!(row.own_settings().merged(&entry.settings)["parked_mb"], 1024);
    // the shipped default
    let catalog = sources.catalog(&MlSettings::read(&scratch.0, |_| String::new()));
    assert_eq!(
        catalog.get("qwen4-35b-a3b-ud-q4_k_xl").unwrap().settings["parked_mb"],
        8192
    );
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
    let catalog = sources.catalog(&MlSettings::read(&scratch.0, |_| String::new()));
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

/// The server's downloads are moqui-ml-meta's `Download` (its own tests: redirects, ranges, the stop) on the outbound
/// client.
#[test]
fn a_download_is_https_only() {
    struct Nothing;
    impl moqui_ml_meta::store::Sink for Nothing {
        fn begin(&mut self, _from: u64) -> std::io::Result<()> {
            Ok(())
        }
        fn write(&mut self, _bytes: &[u8]) -> std::io::Result<()> {
            Ok(())
        }
    }
    use moqui_ml_meta::store::Fetch;
    let refused = HttpFetch::default()
        .get("http://models.example/a.json", 0, &mut Nothing)
        .unwrap_err();
    assert!(refused.contains("is not https"), "{refused}");
    assert_eq!(Outbound.reason(404), "Not Found");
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
