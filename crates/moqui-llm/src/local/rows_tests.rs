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

//! The `LlmLocalModel` and `LlmLocalModelSpeed` rows as the engine and the page read them.

use super::*;

#[test]
fn a_row_reads_as_the_engine_takes_it_and_a_speed_is_kept_per_model_and_device() {
    let facade = moqui_core::testing::open();
    let mut value = facade.make_value(LOCAL_MODEL).unwrap();
    for (field, text) in [
        ("localModelId", "tiny"),
        ("location", "/models/tiny"),
        ("mode", "embed"),
        ("scriptLocation", "/models/tiny/run.js"),
        ("scriptSha256", "ABCDEF"),
        ("settingsJson", r#"{"task": "search"}"#),
        ("device", "cpu"),
    ] {
        value.set(field, Value::string(text));
    }
    value.set("contextLength", Value::I64(512));
    value.set("idleUnloadMinutes", Value::I64(5));
    value.create(&facade).unwrap();
    let mut settings_only = facade.make_value(LOCAL_MODEL).unwrap();
    settings_only.set("localModelId", Value::string("qwen3-embedding-0.6b"));
    settings_only.set("settingsJson", Value::string("[1, 2]"));
    settings_only.create(&facade).unwrap();

    let row = read(&facade, "tiny").unwrap().unwrap();
    assert!(row.is_hand() && row.own_script() && !row.confirmed());
    assert_eq!(
        row.script_sha256.as_deref(),
        Some("abcdef"),
        "a hash compares in lower case"
    );
    assert_eq!(row.settings, Some(serde_json::json!({"task": "search"})));
    assert_eq!((row.context_length, row.idle_unload_minutes), (Some(512), Some(5)));
    // a catalog model's settings: no location, and a settingsJson that is not an object left out
    let catalog = read(&facade, "qwen3-embedding-0.6b").unwrap().unwrap();
    assert!(!catalog.is_hand() && catalog.settings.is_none());
    assert_ne!(row.fingerprint(), catalog.fingerprint());
    assert_eq!(list(&facade).unwrap().len(), 2);

    store_speed(&facade, "tiny", "cpu", 12.34567, "texts/s").unwrap();
    store_speed(&facade, "tiny", "cpu", 20.0, "texts/s").unwrap();
    store_speed(&facade, "tiny", "metal", 80.0, "texts/s").unwrap();
    let speeds = speeds(&facade).unwrap();
    assert_eq!(speeds.len(), 2, "one per model and device, the last kept: {speeds:?}");
    assert!(speeds
        .iter()
        .any(|speed| speed.device == "cpu" && (speed.rate - 20.0).abs() < 1e-9));
}

/// A SHA-256 in hex is 64 characters: a field named for one must not be a type shorter than that (text-short is
/// VARCHAR(63), id VARCHAR(40)), in any entity of the framework's components.
/// A catalog model's `filesMounted`: Y and N as recorded, anything else (a data load that sets none) unknown, which
/// the engine finds out at its first take.
#[test]
fn files_mounted_reads_yes_no_or_unknown() {
    let facade = moqui_core::testing::open();
    for (id, mounted, read) in [
        ("m-yes", Some("Y"), Some(true)),
        ("m-no", Some("N"), Some(false)),
        ("m-unset", None, None),
    ] {
        let mut value = facade.make_value(LOCAL_MODEL).unwrap();
        value.set("localModelId", Value::string(id));
        value.set("filesLocation", Value::string("/mnt/models/m"));
        if let Some(mounted) = mounted {
            value.set("filesMounted", Value::string(mounted));
        }
        value.create(&facade).unwrap();
        let row = read_row(&facade, id);
        assert_eq!(row.files_location.as_deref(), Some("/mnt/models/m"), "{id}");
        assert_eq!(row.files_mounted, read, "{id}");
    }
}

fn read_row(facade: &EntityFacade, id: &str) -> LocalModelRow {
    read(facade, id).unwrap().expect("the row")
}

#[test]
fn every_sha256_field_of_the_base_components_holds_64_characters() {
    let components = moqui_core::testing::framework_dir().join("..");
    let mut short = Vec::new();
    for component in std::fs::read_dir(&components).unwrap().filter_map(Result::ok) {
        let Ok(files) = std::fs::read_dir(component.path().join("entity")) else {
            continue;
        };
        for file in files.filter_map(Result::ok) {
            let path = file.path();
            if path.extension().and_then(|ext| ext.to_str()) != Some("xml") {
                continue;
            }
            let text = std::fs::read_to_string(&path).unwrap();
            for field in text.split("<field ").skip(1) {
                let attr = |name: &str| {
                    field
                        .split(&format!("{name}=\""))
                        .nth(1)
                        .and_then(|rest| rest.split('"').next())
                        .unwrap_or_default()
                        .to_string()
                };
                let (name, kind) = (attr("name"), attr("type"));
                if name.to_ascii_lowercase().contains("sha256")
                    && matches!(kind.as_str(), "id" | "text-short" | "text-indicator")
                {
                    short.push(format!("{}: {name} {kind}", path.display()));
                }
            }
        }
    }
    assert!(short.is_empty(), "{short:?}");
}
