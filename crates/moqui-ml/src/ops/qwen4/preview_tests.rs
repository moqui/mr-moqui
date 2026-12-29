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

use serde_json::json;

use super::*;

const GIB: u64 = 1 << 30;

#[test]
fn the_settings_are_read_as_the_script_passes_them() {
    let config = PlacementConfig::of_settings(
        &json!({"max_tokens": 131072, "kv_cache": "fp8", "mtp_drafts": 0, "parked_mb": 8192, "reserve_mb": 1024,
                "cpu_expert_layers": 3, "second_device": "none", "prefill_chunk": 1024}),
        "cuda:0",
    )
    .unwrap();
    assert_eq!(config.device, "cuda:0");
    assert_eq!((config.context, config.contexts), (131072, None));
    assert_eq!(config.kv_cache, KvCache::Fp8);
    assert!(!config.mtp);
    assert_eq!((config.reserve, config.prefill_chunk), (GIB, 1024));
    assert_eq!((config.cpu_expert_layers, config.second_device), (Some(3), None));
    // the script's defaults: 8192 tokens, the MTP block, the plan's own contexts; a number set is kept
    let defaults = PlacementConfig::of_settings(&json!({"contexts": 2}), "cpu").unwrap();
    assert_eq!(
        (defaults.context, defaults.contexts, defaults.mtp),
        (8192, Some(2), true)
    );
    assert_eq!(defaults.second_device, None, "no second GPU beside a CPU");
    let bad = PlacementConfig::of_settings(&json!({"kv_cache": "bf16"}), "cuda:0");
    assert!(bad.unwrap_err().to_string().contains("auto, f32, f16 or fp8"));
}

#[test]
fn auto_uses_a_vulkan_peer_unless_cpu_layers_are_fixed() {
    let mut config = PlacementConfig {
        device: "vulkan:1".into(),
        ..PlacementConfig::default()
    };
    let peer = |cfg: &PlacementConfig| {
        assert_eq!(cfg.device, "vulkan:1");
        Some("vulkan:0".to_string())
    };
    for option in [None, Some("auto")] {
        config.choose_second(option, peer);
        assert_eq!(config.second_device.as_deref(), Some("vulkan:0"));
        assert!(config.auto_vulkan_second);
    }
    config.choose_second(Some("auto"), |_| None);
    assert_eq!(config.second_device, None);
    config.cpu_expert_layers = Some(2);
    config.choose_second(Some("auto"), peer);
    assert_eq!(config.second_device, None);
    for (option, expected) in [("none", None), ("", None), ("vulkan:3", Some("vulkan:3"))] {
        config.choose_second(Some(option), |_| panic!("explicit choice needs no search"));
        assert_eq!(config.second_device.as_deref(), expected);
        assert!(!config.auto_vulkan_second);
    }
    config.device = "cuda:0".into();
    config.choose_second(None, |_| Some("cuda:1".to_string()));
    assert_eq!(config.second_device.as_deref(), Some("cuda:1"));
    assert!(!config.auto_vulkan_second);
}

#[test]
fn vulkan_peers_are_ranked_after_other_models_take_or_release_memory() {
    let mut config = PlacementConfig::default();
    let peers = |cfg: &PlacementConfig| {
        cfg.vulkan_peer([("vulkan:1".into(), 10 * GIB), ("vulkan:2".into(), 9 * GIB)].into_iter())
    };
    assert_eq!(peers(&config).as_deref(), Some("vulkan:1"));
    config.others.push(("vulkan:1".into(), (2 * GIB) as i64));
    assert_eq!(peers(&config).as_deref(), Some("vulkan:2"));
    config.others.push(("vulkan:1".into(), -(GIB as i64)));
    assert_eq!(peers(&config).as_deref(), Some("vulkan:1"));
}

#[test]
fn the_body_is_the_first_shard_or_the_one_named() {
    let dir = Path::new("/models/q");
    let files = vec![
        "UD-Q4_K_XL/Qwen4-UD-Q4_K_XL-00001-of-00002.gguf".to_string(),
        "UD-Q4_K_XL/Qwen4-UD-Q4_K_XL-00002-of-00002.gguf".to_string(),
    ];
    assert_eq!(
        body_of(dir, &files, &json!({})),
        Some(dir.join("UD-Q4_K_XL/Qwen4-UD-Q4_K_XL-00001-of-00002.gguf"))
    );
    assert_eq!(
        body_of(dir, &files, &json!({"body": "Qwen4-UD-Q4_K_XL-00002-of-00002.gguf"})),
        Some(dir.join("UD-Q4_K_XL/Qwen4-UD-Q4_K_XL-00002-of-00002.gguf"))
    );
    // not a Qwen4 model's files: no plan to give
    assert_eq!(
        report_of(dir, &["model.gguf".to_string()], &json!({}), "cpu", &[]),
        None
    );
}

#[test]
fn a_missing_body_is_a_refusal_that_says_why() {
    let files = vec!["Qwen4-00001-of-00002.gguf".to_string()];
    let report = report_of(
        Path::new("/nonexistent"),
        &files,
        &json!({"max_tokens": 4096}),
        "cpu",
        &[],
    )
    .unwrap();
    assert_eq!(report.context, 4096);
    assert!(
        report
            .refused
            .as_deref()
            .is_some_and(|why| why.contains("/nonexistent")),
        "{report:?}"
    );
}

#[test]
fn a_plan_reports_where_each_part_goes() {
    let sizes = ModelSizes {
        dense: 2 * GIB,
        experts: vec![GIB; 4],
        kv_per_token: 1 << 10,
        state: 0,
        layer_dense: vec![GIB / 4; 4],
        layer_kv_per_token: vec![0, 0, 0, 1 << 10],
        layer_state: vec![0; 4],
        layer_index_per_token: vec![0; 4],
        mtp: 0,
        mtp_kv_per_token: 0,
        cpu_prompts: vec![false; 4],
    };
    let config = PlacementConfig {
        device: "cuda:0".to_string(),
        device_memory: Some(GIB * 11 / 2 + GIB / 2),
        context: 1 << 20,
        contexts: None,
        prefill_chunk: 0,
        kv_cache: KvCache::Auto,
        ..PlacementConfig::default()
    };
    let plan = Plan::new(&config, &sizes, None).unwrap();
    let report = report(&plan, &config);
    assert_eq!(report.device, "cuda:0");
    assert_eq!((report.layers, report.cpu_layers), (4, plan.cpu_expert_layers));
    assert_eq!(report.device_layers, 4 - plan.cpu_expert_layers);
    assert_eq!((report.contexts, report.contexts_chosen), (plan.contexts, true));
    assert_eq!(report.kv_cache, "f16");
    assert_eq!(report.cache, plan.cache);
    assert_eq!(report.second_device, None);
    assert_eq!(
        report.contexts_limit.as_deref(),
        Some("a second would move experts off the GPU")
    );
    assert_eq!(report.device_free, plan.device_free());
    assert!(
        report
            .text
            .contains("(chosen: a second would move experts off the GPU)"),
        "{}",
        report.text
    );
}
