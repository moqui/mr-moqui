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

use moqui_lib::object::Value;
use moqui_ml_meta::catalog::Catalog;
use serde_json::json;

use super::*;

const SHA: &str = "0437e45c94563b09e13cb7a64478fc406947a93cb34a7e05870fc8dcd48e23fd";
const GIB: u64 = 1 << 30;

/// A chat model for a GPU alone, keeping up on `keeps_up_on`, with two offered settings.
fn entry(keeps_up_on: serde_json::Value) -> CatalogEntry {
    let text = json!({"format": 1, "models": [{
        "id": "big-chat", "mode": "chat", "name": "Big Chat", "script": "component://framework/ml/qwen4.js",
        "settings": {"places_itself": true, "max_tokens": 65536, "kv_cache": "auto"},
        "files": [{"path": "big-00001-of-00002.gguf", "url": "https://example.com/a.gguf", "sha256": SHA, "size": 10}],
        "licence": {"code": "Apache-2.0", "weights": "Apache-2.0"}, "attribution": "Big",
        "devices": ["gpu"], "keeps_up_on": keeps_up_on,
        "settings_offered": [
            {"name": "contexts", "type": "integer", "min": 1, "max": 16, "unset": "as many as fit"},
            {"name": "kv_cache", "type": "choice", "choices": ["auto", "fp8"]}
        ]
    }]})
    .to_string();
    let catalog = Catalog::parse(&text, "test").expect("parses");
    assert!(catalog.problems.is_empty(), "{:?}", catalog.problems);
    catalog.models[0].clone()
}

fn field<'a>(row: &'a Value, key: &str) -> &'a Value {
    match row {
        Value::Map(map) => map.get(key).expect(key),
        _ => panic!("a map"),
    }
}

fn text_of(value: &Value) -> String {
    moqui_lib::object::to_plain_string(value)
}

#[test]
fn a_setting_is_set_and_cleared_on_the_rows_json() {
    let own = with_setting(Some(&json!({"kv_cache": "fp8"})), "contexts", Some(json!(2))).unwrap();
    assert_eq!(own, json!({"kv_cache": "fp8", "contexts": 2}));
    let cleared = with_setting(Some(&own), "kv_cache", None).unwrap();
    assert_eq!(cleared, json!({"contexts": 2}));
    assert_eq!(with_setting(Some(&cleared), "contexts", None), None);
}

#[test]
fn a_setting_row_says_where_its_value_comes_from() {
    let entry = entry(json!(["cuda"]));
    let (contexts, kv) = (&entry.settings_offered[0], &entry.settings_offered[1]);
    let unset = setting_row("big-chat", contexts, &entry.settings, None);
    assert_eq!(text_of(field(&unset, "valueText")), "as many as fit");
    assert_eq!(text_of(field(&unset, "sourceText")), "Not set");
    assert_eq!(text_of(field(&unset, "allowedText")), "1 to 16");
    let set = setting_row("big-chat", contexts, &entry.settings, Some(&json!({"contexts": 3})));
    assert_eq!(
        (text_of(field(&set, "valueText")), text_of(field(&set, "storedValue"))),
        ("3".to_string(), "3".to_string())
    );
    let catalogs = setting_row("big-chat", kv, &entry.settings, None);
    assert_eq!(text_of(field(&catalogs, "valueText")), "auto");
    assert_eq!(text_of(field(&catalogs, "sourceText")), "The catalog's");
    assert_eq!(field(&catalogs, "pickValue"), &Value::Bool(true));
}

#[test]
fn the_plan_says_what_goes_on_each_device_and_the_contexts() {
    let plan = PlanReport {
        device: "cuda:0".to_string(),
        budget: 15 * GIB,
        fixed: 6 * GIB,
        device_experts: 8 * GIB,
        layers: 40,
        device_layers: 21,
        second_device: Some("cuda:1".to_string()),
        second_layers: 19,
        second_used: 12 * GIB,
        second_budget: 15 * GIB,
        context: 131072,
        contexts: 2,
        contexts_chosen: true,
        cache: 5 * GIB,
        kv_cache: "f16".to_string(),
        device_free: GIB,
        second_free: 3 * GIB,
        ..PlanReport::default()
    };
    let lines = plan_lines(&plan);
    assert_eq!(lines.len(), 3, "{lines:?}");
    assert!(
        lines[0].starts_with("On cuda:0: 14.0 GiB of the 15.0 GiB it may use, 1.0 GiB left free"),
        "{lines:?}"
    );
    assert!(
        lines[0].contains("the experts of 21 of its 40 layers 8.0 GiB"),
        "{lines:?}"
    );
    assert_eq!(
        lines[1],
        "On cuda:1: the first 19 layers whole, 12.0 GiB of the 15.0 GiB it may use, 3.0 GiB left free"
    );
    assert_eq!(
        lines[2],
        "2 contexts of 131072 tokens (chosen from the memory the weights leave), their caches 5.0 GiB (the attention \
         cache at f16, QSA's block keys at f32)"
    );
    let sees = plan_lines(&PlanReport {
        vision: Some("the vision tower on cuda:1 (0.8 GiB)".to_string()),
        ..plan.clone()
    });
    assert_eq!(sees[3], "Images: the vision tower on cuda:1 (0.8 GiB)");
    let kept = plan_lines(&PlanReport {
        reserve_others: 8 * GIB,
        ..plan.clone()
    });
    assert!(
        kept[2].contains("keeping 8.0 GiB on each GPU it uses for the other models"),
        "{kept:?}"
    );
    // one context chosen: why not a second, and no reserve said kept
    let limited = plan_lines(&PlanReport {
        contexts: 1,
        contexts_limit: Some("a second would move a layer to the second GPU".to_string()),
        ..plan.clone()
    });
    assert!(
        limited[2].starts_with("1 context of 131072 tokens (chosen: a second would move a layer to the second GPU)"),
        "{limited:?}"
    );
    let one = PlanReport {
        second_device: None,
        cpu_layers: 19,
        host_experts: 9 * GIB,
        contexts: 1,
        contexts_chosen: false,
        ..plan
    };
    let lines = plan_lines(&one);
    assert_eq!(lines[1], "In RAM: the experts of the first 19 layers, 9.0 GiB");
    assert!(lines[2].starts_with("1 context of 131072 tokens (as set)"), "{lines:?}");
}

#[test]
fn a_gpu_model_names_the_helper_it_wants_when_that_is_not_here() {
    let entry = entry(json!(["cuda"]));
    let none = |_: &str| false;
    let some = |_: &str| true;
    // not installed, no helper yet: named, with how to build it
    let note = helper_note(&entry, None, &none).expect("a note");
    assert!(
        note.contains("moqui-ml-helper-cuda") && note.contains("./moq build --ml-helper cuda"),
        "{note}"
    );
    assert!(note.contains("no newer than the driver"), "{note}");
    // a helper with a CUDA GPU: nothing to say
    assert_eq!(helper_note(&entry, Some(&["cuda"]), &none), None);
    // installed, but the helper running has no CUDA GPU
    let note = helper_note(&entry, Some(&[]), &some).expect("a note");
    assert!(note.contains("the model helper running has none"), "{note}");
    // installed and no helper has said hello yet: where it is, which ml@helper auto takes
    let note = helper_note(&entry, None, &some).expect("a note");
    assert!(note.contains("no helper has started yet"), "{note}");
    // a Vulkan model asks for the default helper built with glslc (plans/archive/Candle-Vulkan.md V6)
    let vulkan = entry_with_vulkan();
    let note = helper_note(&vulkan, Some(&["cuda"]), &none).expect("a note");
    assert!(
        note.contains("built where glslc is") && note.contains("the helper running has none"),
        "{note}"
    );
    assert_eq!(helper_note(&vulkan, Some(&["vulkan"]), &none), None);
    // an integrated Vulkan GPU is not the discrete one the model keeps up on
    let note = helper_note(&vulkan, Some(&["vulkan-integrated"]), &none).expect("a note");
    assert!(note.contains("the helper running has none"), "{note}");
}

fn entry_with_vulkan() -> CatalogEntry {
    entry(json!(["vulkan"]))
}

#[test]
fn a_model_for_any_device_wants_no_helper_and_the_context_comes_from_the_row() {
    let mut any = entry(json!([]));
    any.devices.clear();
    assert_eq!(helper_note(&any, None, &|_: &str| false), None);
    assert_eq!(context_window(&any, None), 65536);
    let row = LocalModelRow {
        context_length: Some(32768),
        ..LocalModelRow::default()
    };
    assert_eq!(context_window(&any, Some(&row)), 32768);
}

#[test]
fn a_model_with_no_room_says_so_by_its_plan_or_its_need() {
    let need = moqui_ml_meta::store::need::Need {
        weights_bytes: 20 * GIB,
        working_bytes: 4 * GIB,
        exact: true,
    };
    let mut report = FitReport {
        fit: Fit::TooLarge,
        device: Some("cuda:0".to_string()),
        need,
        free: Some(16 * GIB),
        total: None,
        note: None,
        plan: None,
    };
    let why = no_room("Big Chat", &report).unwrap();
    assert!(why.starts_with("Big Chat does not fit on cuda:0: needs 24"), "{why}");
    // a model that places itself goes by its plan, which may put part of it in RAM
    report.plan = Some(PlanReport::default());
    assert_eq!(no_room("Big Chat", &report), None);
    report.plan = Some(PlanReport {
        refused: Some("4 contexts need 30 GiB".to_string()),
        ..PlanReport::default()
    });
    assert_eq!(no_room("Big Chat", &report).as_deref(), Some("4 contexts need 30 GiB"));
    report.plan = None;
    report.fit = Fit::Tight;
    assert_eq!(no_room("Big Chat", &report), None);
}

#[test]
fn glimmer_placement_splits_window_and_global_memory() {
    let plan = PlanReport {
        glimmer: Some(vec![moqui_ml_proto::types::GlimmerDevice {
            device: "cuda:1".into(),
            weights: GIB,
            window_kv: GIB / 2,
            global_kv: GIB / 4,
            ..Default::default()
        }]),
        kv_cache: "int4".into(),
        context: 131072,
        contexts: 2,
        ..Default::default()
    };
    let text = plan_lines(&plan).join(" ");
    assert!(
        text.contains("int4")
            && text.contains("cuda:1")
            && text.contains("window cache 512 MiB")
            && text.contains("global cache 256 MiB"),
        "{text}"
    );
    assert!(!text.contains("QSA") && !text.contains("expert"));
}
