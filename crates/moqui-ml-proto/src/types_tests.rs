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
use moqui_ml_meta::catalog::Catalog;
use serde_json::json;

fn entry(devices: Value) -> CatalogEntry {
    let text = json!({"format": 1, "models": [{
        "id": "m",
        "mode": "tts",
        "script": "component://framework/ml/m.js",
        "devices": devices,
        "repository": "a/b",
        "revision": "0123456789abcdef0123456789abcdef01234567",
        "files": [{"path": "model.safetensors", "sha256": "0".repeat(64), "size": 1000}],
        "licence": {"code": "MIT", "weights": "MIT"},
        "attribution": "nobody"
    }]});
    let catalog = Catalog::parse(&text.to_string(), "test").expect("parses");
    assert!(catalog.problems.is_empty(), "{:?}", catalog.problems);
    catalog.models[0].clone()
}

/// A model that computes on the CPU alone is placed there on a server whose engine is on a GPU, even when its row names one:
/// placed on the GPU, it would take room there that other models are then refused.
#[test]
fn a_model_for_the_cpu_alone_is_placed_there_whatever_the_engine_or_its_row_says() {
    let models = std::env::temp_dir().join(format!("moqui-ml-proto-types-{}", std::process::id()));
    std::fs::create_dir_all(models.join("m")).expect("a directory");
    let header = br#"{"w":{"dtype":"F32","shape":[1],"data_offsets":[0,4]}}"#;
    let mut weights = (header.len() as u64).to_le_bytes().to_vec();
    weights.extend(header);
    weights.extend([0; 4]);
    std::fs::write(models.join("m/model.safetensors"), weights).expect("the weights");
    let store = Store::new(models.clone(), Vec::new());
    let held_on = |device: Option<DeviceKind>| match device {
        Some(DeviceKind::Cpu) => HeldOn::Cpu,
        _ => HeldOn::Gpu,
    };
    let own = OwnSettings {
        device: Some("cuda:0".to_string()),
        ..OwnSettings::default()
    };
    let device = |entry: &CatalogEntry, own: Option<&OwnSettings>| {
        ModelSpec::from_catalog_own(entry, &store, PathBuf::from("m.js"), Vec::new(), own, &held_on)
            .expect("a spec")
            .device
    };
    let on_cpu = entry(json!(["cpu"]));
    assert_eq!(device(&on_cpu, None), Some(DeviceKind::Cpu));
    assert_eq!(device(&on_cpu, Some(&own)), Some(DeviceKind::Cpu));
    let either = entry(json!(["cpu", "gpu"]));
    assert_eq!(device(&either, None), None);
    assert_eq!(
        device(&either, Some(&own)),
        Some(DeviceKind::parse("cuda:0").expect("a device"))
    );
    let _ = std::fs::remove_dir_all(models);
}
