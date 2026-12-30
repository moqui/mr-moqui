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

const REV: &str = "97b0c614be4d77ee51c0cef4e5f07c00f9eb65b3";
const SHA: &str = "0437e45c94563b09e13cb7a64478fc406947a93cb34a7e05870fc8dcd48e23fd";

fn entry(id: &str, extra: serde_json::Value) -> serde_json::Value {
    let mut entry = serde_json::json!({
        "id": id,
        "mode": "embed",
        "script": "component://framework/ml/qwen3_embed.js",
        "repository": "Qwen/Qwen3-Embedding-0.6B",
        "revision": REV,
        "files": [{"path": "model.safetensors", "sha256": SHA, "size": 1191586416u64},
                  {"path": "1_Pooling/config.json", "sha256": SHA, "size": 313}],
        "licence": {"code": "Apache-2.0", "weights": "Apache-2.0"},
        "attribution": "Qwen3-Embedding by the Qwen team (Apache-2.0)",
        "embedding": {"dims": 1024, "query_prefix": "Query: "}
    });
    for (key, value) in extra.as_object().expect("an object") {
        if value.is_null() {
            entry.as_object_mut().expect("object").remove(key);
        } else {
            entry[key] = value.clone();
        }
    }
    entry
}

fn catalog(models: Vec<serde_json::Value>) -> String {
    serde_json::json!({"format": 1, "models": models}).to_string()
}

#[test]
fn an_entry_parses_with_its_urls_made_from_the_revision() {
    let text = catalog(vec![entry(
        "qwen3-embedding-0.6b",
        serde_json::json!({"languages": ["en"], "working_memory_mb": 300, "settings": {"pooling": "last"}}),
    )]);
    let catalog = Catalog::parse(&text, "framework ml/catalog.json").expect("parses");
    assert!(catalog.problems.is_empty(), "{:?}", catalog.problems);
    let model = catalog.get("qwen3-embedding-0.6b").expect("the entry");
    assert_eq!(model.mode, Mode::Embed);
    assert_eq!(model.name, "qwen3-embedding-0.6b");
    assert_eq!(
        model.files[0].url,
        format!("https://huggingface.co/Qwen/Qwen3-Embedding-0.6B/resolve/{REV}/model.safetensors")
    );
    assert_eq!(model.working_bytes, 300 * 1024 * 1024);
    assert_eq!(model.settings["pooling"], "last");
    assert_eq!(model.embedding.as_ref().map(|e| e.dims), Some(1024));
    assert_eq!(model.weight_files().count(), 1);
    assert_eq!(model.download_bytes(), 1191586416 + 313);
    assert_eq!(model.source, "framework ml/catalog.json");
}

#[test]
fn a_bad_entry_is_skipped_and_the_rest_kept() {
    let text = catalog(vec![
        entry("good", serde_json::json!({})),
        entry(
            "pickled",
            serde_json::json!({"files": [{"path": "pytorch_model.bin", "sha256": SHA, "size": 10}]}),
        ),
        entry("BadId", serde_json::json!({})),
        entry("floating", serde_json::json!({"revision": "main"})),
        entry("no-embedding", serde_json::json!({"embedding": null})),
        entry(
            "escape",
            serde_json::json!({"files": [{"path": "../x.safetensors", "sha256": SHA, "size": 10}]}),
        ),
        entry("typo", serde_json::json!({"licnece": "MIT"})),
        entry(
            "plain-http",
            serde_json::json!({"files": [{"path": "a.gguf", "url": "http://x/a.gguf", "sha256": SHA, "size": 10}]}),
        ),
        entry("good", serde_json::json!({})),
        serde_json::json!("not an object"),
        entry(
            "tts-one",
            serde_json::json!({"mode": "tts", "embedding": null, "voices": [{"id": "ryan", "language": "en"}]}),
        ),
    ]);
    let catalog = Catalog::parse(&text, "test").expect("parses");
    let ids: Vec<&str> = catalog.models.iter().map(|m| m.id.as_str()).collect();
    assert_eq!(ids, ["good", "tts-one"]);
    let messages: Vec<String> = catalog.problems.iter().map(ToString::to_string).collect();
    assert_eq!(messages.len(), 9, "{messages:#?}");
    let has = |id: &str, text: &str| {
        assert!(
            catalog
                .problems
                .iter()
                .any(|p| p.id.as_deref() == Some(id) && p.message.contains(text)),
            "{id}: {text} in {messages:#?}"
        );
    };
    has("pickled", "pickle");
    has("BadId", "lower case");
    has("floating", "pinned commit");
    has("no-embedding", "dims");
    has("escape", "relative path");
    has("typo", "licnece");
    has("plain-http", "https");
    has("good", "already in the catalog");
    assert!(
        messages.iter().any(|m| m.starts_with("test: model 9:")),
        "{messages:#?}"
    );
    assert_eq!(catalog.get("tts-one").expect("tts").voices[0].id, "ryan");
}

#[test]
fn a_file_that_is_not_a_catalog_is_an_error() {
    assert!(Catalog::parse("{", "a")
        .expect_err("not JSON")
        .message
        .contains("not JSON"));
    assert!(Catalog::parse("[]", "a").expect_err("array").message.contains("object"));
    assert!(Catalog::parse("{}", "a")
        .expect_err("no models")
        .message
        .contains("models"));
    let future = serde_json::json!({"format": 2, "models": []}).to_string();
    assert!(Catalog::parse(&future, "a")
        .expect_err("format")
        .message
        .contains("format 2"));
}

#[test]
fn two_catalogs_merge_and_keep_ids_unique() {
    let mut catalog = Catalog::parse(&catalog(vec![entry("one", serde_json::json!({}))]), "a").expect("a");
    catalog
        .add(
            &catalog_text(vec![
                entry("one", serde_json::json!({})),
                entry("two", serde_json::json!({})),
            ]),
            "b",
        )
        .expect("b");
    let ids: Vec<(&str, &str)> = catalog
        .models
        .iter()
        .map(|m| (m.id.as_str(), m.source.as_str()))
        .collect();
    assert_eq!(ids, [("one", "a"), ("two", "b")]);
    assert_eq!(catalog.problems.len(), 1);
}

fn catalog_text(models: Vec<serde_json::Value>) -> String {
    catalog(models)
}

#[test]
fn file_kinds_and_paths() {
    assert!(check_file_kind("model-00001-of-00002.safetensors", 5 << 30).is_ok());
    assert!(check_file_kind("model.Q4_K_M.gguf", 1).is_ok());
    assert!(check_file_kind("merges.txt", 1).is_ok());
    assert!(check_file_kind("tokenizer.json", MAX_TEXT_FILE + 1).is_err());
    assert!(check_file_kind("model.pth", 1).expect_err("pickle").contains("pickle"));
    assert!(check_file_kind("model.onnx", 1).is_err());
    for tiny_asr in [
        "models/en-es-it-pt.tzf.gz",
        "models/silero_vad.onnx.gz",
        "models/tinylid.bin.gz",
    ] {
        assert!(check_file_kind(tiny_asr, 1).is_ok(), "{tiny_asr}");
    }
    for other in [
        "model.gz",
        "model.bin.gz",
        "model.pth.gz",
        "tinylid.bin",
        "x-tinylid.bin.gz",
        "model.tar.gz",
    ] {
        assert!(check_file_kind(other, 1).is_err(), "{other}");
    }
    assert!(check_file_kind("run.py", 1).is_err());
    assert!(check_relative_path("speech_tokenizer/model.safetensors").is_ok());
    for bad in ["", "/etc/passwd", "a//b", "./a", "a/../b", ".cache/x", "c:\\x", "a\\b"] {
        assert!(check_relative_path(bad).is_err(), "{bad}");
    }
    assert!(check_id("qwen3-tts-0.6b-customvoice").is_ok());
    assert!(check_id("-x").is_err() && check_id(&"a".repeat(65)).is_err() && check_id("a/b").is_err());
}

#[test]
fn an_entry_says_the_part_of_the_engine_it_needs_and_that_it_runs_on_the_cpu_alone() {
    let text = catalog(vec![
        entry("plain", serde_json::json!({})),
        entry(
            "small",
            serde_json::json!({"requires": ["small-speech"], "devices": ["cpu"]}),
        ),
        entry("either", serde_json::json!({"devices": ["cpu", "gpu"]})),
        entry("unknown", serde_json::json!({"requires": ["large-speech"]})),
    ]);
    let catalog = Catalog::parse(&text, "test").expect("parses");
    let of = |id: &str| catalog.get(id).map(|e| (e.requires.join(","), e.cpu_only()));
    assert_eq!(of("plain"), Some((String::new(), false)));
    assert_eq!(of("small"), Some(("small-speech".to_string(), true)));
    assert_eq!(of("either"), Some((String::new(), false)));
    assert_eq!(of("unknown"), None, "a part no build has");
    assert!(
        format!("{:?}", catalog.problems).contains("large-speech"),
        "{:?}",
        catalog.problems
    );
}

/// A weight file may say how its script loads it (`only`, `quantize: false`), for the memory need; another file may not.
#[test]
fn a_weight_file_says_how_its_script_loads_it() {
    let files = serde_json::json!([
        {"path": "model.safetensors", "sha256": SHA, "size": 10},
        {"path": "codec/model.safetensors", "sha256": SHA, "size": 10, "only": "decoder.", "quantize": false}
    ]);
    let text = catalog(vec![entry("loads", serde_json::json!({"files": files}))]);
    let parsed = Catalog::parse(&text, "test").expect("parses");
    assert!(parsed.problems.is_empty(), "{:?}", parsed.problems);
    let model = parsed.get("loads").expect("the entry");
    assert_eq!(model.files[0].load, FileLoad::default());
    assert_eq!(
        model.files[1].load,
        FileLoad {
            only: Some("decoder.".to_string()),
            quantize: false,
            ..FileLoad::default()
        }
    );
    let json = serde_json::to_value(&model.files[1]).expect("serializes");
    assert_eq!(
        (json["only"].as_str(), json["quantize"].as_bool()),
        (Some("decoder."), Some(false))
    );
    assert!(serde_json::to_value(&model.files[0])
        .expect("serializes")
        .get("quantize")
        .is_none());
    let bad = serde_json::json!([{"path": "config.json", "sha256": SHA, "size": 10, "only": "x."}]);
    let parsed =
        Catalog::parse(&catalog(vec![entry("bad", serde_json::json!({"files": bad}))]), "test").expect("parses");
    assert!(
        parsed.problems[0].message.contains("weight file"),
        "{:?}",
        parsed.problems
    );
}

/// A file's dtype rules read with their names as the catalog writes them, and refuse an unknown dtype or device class.
#[test]
fn a_weight_file_says_what_dtype_its_script_loads_it_at() {
    let files = serde_json::json!([
        {"path": "model.safetensors", "sha256": SHA, "size": 10,
         "dtype_instead": {"float16": "f32"}, "dtype_on": {"vulkan-integrated": "float32"}},
        {"path": "codec/model.safetensors", "sha256": SHA, "size": 10, "dtype": "f32"}
    ]);
    let text = catalog(vec![entry("dtypes", serde_json::json!({"files": files}))]);
    let parsed = Catalog::parse(&text, "test").expect("parses");
    assert!(parsed.problems.is_empty(), "{:?}", parsed.problems);
    let model = parsed.get("dtypes").expect("the entry");
    let talker = &model.files[0].load;
    assert_eq!(talker.dtype_for(Some("half"), Some("cuda")).as_deref(), Some("f32"));
    assert_eq!(
        talker.dtype_for(Some("bf16"), Some("vulkan-integrated")).as_deref(),
        Some("bf16")
    );
    assert_eq!(
        talker.dtype_for(None, Some("vulkan-integrated")).as_deref(),
        Some("f32")
    );
    assert_eq!(talker.dtype_for(None, Some("cuda")), None);
    assert_eq!(
        model.files[1].load.dtype_for(Some("bf16"), None).as_deref(),
        Some("f32")
    );
    for bad in [
        serde_json::json!({"path": "model.safetensors", "sha256": SHA, "size": 10, "dtype": "f8"}),
        serde_json::json!({"path": "model.safetensors", "sha256": SHA, "size": 10, "dtype_on": {"rocm": "f32"}}),
        serde_json::json!({"path": "config.json", "sha256": SHA, "size": 10, "dtype": "f32"}),
    ] {
        let parsed = Catalog::parse(
            &catalog(vec![entry("bad", serde_json::json!({"files": [bad]}))]),
            "test",
        )
        .expect("parses");
        assert_eq!(parsed.problems.len(), 1, "{bad}");
    }
}

/// A family's variants share a mode; a family is no model's id and no id is a family; `devices` hints read.
#[test]
fn a_family_groups_variants_of_one_mode() {
    let stt = |id: &str, family: &str, devices: serde_json::Value| {
        entry(
            id,
            serde_json::json!({"mode": "stt", "embedding": null, "family": family, "devices": devices}),
        )
    };
    let text = catalog(vec![
        stt("asr-small", "asr", serde_json::json!(["cpu", "gpu"])),
        stt("asr-large", "asr", serde_json::json!(["gpu"])),
        entry("asr-embed", serde_json::json!({"family": "asr"})),
        stt("asr", "other", serde_json::json!([])),
        stt("asr-odd", "asr-small", serde_json::json!([])),
    ]);
    let parsed = Catalog::parse(&text, "test").expect("parses");
    let ids: Vec<&str> = parsed.family("asr").iter().map(|m| m.id.as_str()).collect();
    assert_eq!(ids, ["asr-small", "asr-large"]);
    assert!(parsed.is_family("asr") && !parsed.is_family("asr-small"));
    assert_eq!(parsed.problems.len(), 3, "{:?}", parsed.problems);
    assert!(
        parsed.problems[0].message.contains("of stt models"),
        "{:?}",
        parsed.problems
    );
    assert!(
        parsed.problems[1].message.contains("a family's name"),
        "{:?}",
        parsed.problems
    );
    assert!(
        parsed.problems[2].message.contains("a model's id"),
        "{:?}",
        parsed.problems
    );
    let small = parsed.get("asr-small").expect("small");
    let large = parsed.get("asr-large").expect("large");
    assert!(small.for_cpu() && small.for_gpu() && !small.gpu_only());
    assert!(large.gpu_only() && !large.for_cpu());
    let plain = Catalog::parse(&catalog(vec![entry("plain", serde_json::json!({}))]), "test").expect("parses");
    let plain = plain.get("plain").expect("plain");
    assert!(plain.family.is_none() && plain.for_cpu() && plain.for_gpu());
    assert!(plain.keeps_up_on(Some("vulkan")) && plain.keeps_up_on(Some("cpu")));
}

/// `keeps_up_on` (plans/archive/ML-Helper.md H3, H7): the device classes a variant keeps up on, as `dtype_on` names
/// them.
#[test]
fn a_variant_names_the_device_classes_it_keeps_up_on() {
    let text = catalog(vec![
        entry(
            "tts-large",
            serde_json::json!({"family": "tts", "keeps_up_on": ["metal", "cpu", "cuda", "metal"]}),
        ),
        entry("tts-odd", serde_json::json!({"family": "tts", "keeps_up_on": ["rocm"]})),
    ]);
    let parsed = Catalog::parse(&text, "test").expect("parses");
    assert_eq!(parsed.problems.len(), 1, "{:?}", parsed.problems);
    assert!(
        parsed.problems[0].message.contains("vulkan-integrated"),
        "{:?}",
        parsed.problems
    );
    let large = parsed.get("tts-large").expect("large");
    assert_eq!(large.keeps_up_on, ["cpu", "cuda", "metal"]);
    assert!(large.keeps_up_on(Some("cuda")) && large.keeps_up_on(Some("cpu")) && large.keeps_up_on(None));
    assert!(!large.keeps_up_on(Some("vulkan")) && !large.keeps_up_on(Some("vulkan-integrated")));
    // a discrete Vulkan GPU and an integrated one are classes of their own
    let vulkan = Catalog::parse(
        &catalog(vec![entry("tts-vk", serde_json::json!({"keeps_up_on": ["vulkan"]}))]),
        "test",
    )
    .expect("parses");
    let vulkan = vulkan.get("tts-vk").expect("vk");
    assert!(vulkan.keeps_up_on(Some("vulkan")) && !vulkan.keeps_up_on(Some("vulkan-integrated")));
}

#[test]
fn an_entry_offers_settings_and_a_chat_model_its_agent_defaults() {
    let chat = |extra: serde_json::Value| {
        let mut base = serde_json::json!({
            "mode": "chat",
            "embedding": null,
            "settings": {"kv_cache": "auto"},
            "settings_offered": [
                {"name": "contexts", "type": "integer", "min": 1, "max": 16, "unset": "as many as fit"},
                {"name": "kv_cache", "type": "choice", "choices": ["auto", "fp8"]}
            ],
            "agent": {"tier": "balanced", "max_output": 16000,
                      "reasoning": {"none": {"reasoning_effort": "off"}, "max": {"reasoning_effort": "xhigh"}}}
        });
        for (key, value) in extra.as_object().expect("an object") {
            base[key] = value.clone();
        }
        base
    };
    let text = catalog(vec![
        entry("good", chat(serde_json::json!({}))),
        entry(
            "bad-default",
            chat(serde_json::json!({"settings": {"kv_cache": "f16"}})),
        ),
        entry(
            "bad-level",
            chat(serde_json::json!({"agent": {"reasoning": {"xhigh": {}}}})),
        ),
        entry("not-chat", serde_json::json!({"agent": {"tier": "fast"}})),
    ]);
    let catalog = Catalog::parse(&text, "test").expect("parses");
    let good = catalog.get("good").expect("the good entry");
    assert_eq!(good.settings_offered.len(), 2);
    assert_eq!(good.settings_offered[0].kind, SettingKind::Integer);
    assert_eq!(good.settings_offered[0].unset.as_deref(), Some("as many as fit"));
    let agent = good.agent.as_ref().expect("its agent defaults");
    assert_eq!(
        (agent.tier.as_deref(), agent.max_output),
        (Some("balanced"), Some(16000))
    );
    assert_eq!(agent.reasoning["max"]["reasoning_effort"], "xhigh");
    let skipped: Vec<(Option<&str>, &str)> = catalog
        .problems
        .iter()
        .map(|p| (p.id.as_deref(), p.message.as_str()))
        .collect();
    assert_eq!(skipped.len(), 3, "{skipped:?}");
    assert!(skipped[0].1.contains("its own settings: kv_cache"), "{skipped:?}");
    assert!(skipped[1].1.contains("reasoning level 'xhigh'"), "{skipped:?}");
    assert!(skipped[2].1.contains("a chat model's"), "{skipped:?}");
}

/// The framework's own catalog parses whole, and Qwen4 offers its settings: its contexts left to its plan.
#[test]
fn the_framework_catalog_offers_qwen4_its_settings() {
    let path = std::path::Path::new(env!("CARGO_MANIFEST_DIR"))
        .join("../../runtime/components/base/framework/ml/catalog.json");
    let catalog = Catalog::parse(&std::fs::read_to_string(path).expect("the catalog"), "framework").expect("parses");
    assert!(catalog.problems.is_empty(), "{:?}", catalog.problems);
    let qwen4 = catalog.get("qwen4-35b-a3b-ud-q4_k_xl").expect("Qwen4");
    let contexts = qwen4
        .settings_offered
        .iter()
        .find(|s| s.name == "contexts")
        .expect("contexts offered");
    assert!(contexts.unset.is_some() && qwen4.settings.get("contexts").is_none());
    let kv = qwen4
        .settings_offered
        .iter()
        .find(|s| s.name == "kv_cache")
        .expect("kv_cache offered");
    assert_eq!(kv.choices, ["auto", "f32", "f16", "fp8"]);
    for entry in [qwen4, catalog.get("qwen4-35b-a3b-gsq-rco-iq3_s").expect("Qwen4 IQ3_S")] {
        let second = entry
            .settings_offered
            .iter()
            .find(|s| s.name == "second_device")
            .expect("second GPU");
        assert_eq!(entry.settings["second_device"], "auto");
        for choice in ["auto", "none", "cuda:1", "vulkan:1"] {
            assert!(second.choices.iter().any(|name| name == choice), "{choice} offered");
        }
    }
    assert_eq!(qwen4.keeps_up_on, ["cuda"]);
    let agent = qwen4.agent.as_ref().expect("its agent defaults");
    assert_eq!(agent.reasoning.len(), 5);
}

#[test]
fn nemochonk_pins_the_original_and_the_concise_variant_with_optional_mtp() {
    let path = std::path::Path::new(env!("CARGO_MANIFEST_DIR"))
        .join("../../runtime/components/base/framework/ml/catalog.json");
    let catalog = Catalog::parse(&std::fs::read_to_string(path).unwrap(), "framework").unwrap();
    let model = catalog.get("nemochonk-nano-95b-a7b-preview-mxfp4_moe").unwrap();
    let q3 = catalog.get("nemochonk-nano-95b-a7b-concise-v2-q3_k").unwrap();
    assert_eq!(q3.settings["expert_quant"], "Q3_K");
    assert_eq!(q3.files.len(), 2);
    assert_eq!(q3.download_bytes(), 44_967_374_912 + 727_649_216);
    for (i, f) in q3.files.iter().enumerate() {
        assert!(f.path.ends_with(&format!("Q3_K-{:05}-of-00002.gguf", i + 1)));
        assert!(f.url.ends_with(&format!("/Q3_K/{}", f.path)));
    }
    for entry in [q3, model] {
        assert_eq!(entry.settings["mtp_drafts"], 0);
        assert_eq!(entry.script, model.script);
    }
    assert_eq!(model.download_bytes(), 39_453_921_216 + 15_728_618_464);
    assert_eq!(model.files.len(), 2);
    assert!(model.files[0].path.ends_with("MXFP4_MOE-00001-of-00002.gguf"));
    assert!(model.files[1].path.ends_with("MXFP4_MOE-00002-of-00002.gguf"));
    assert!(model.vision.is_none());
    assert!(model.notice.as_deref().unwrap().contains("LICENSE.md"));
    let levels = &model.agent.as_ref().unwrap().reasoning;
    assert_eq!(levels["none"]["reasoning_effort"], "low");
    assert_eq!(levels["medium"]["reasoning_effort"], "high");
    assert_eq!(levels["max"]["reasoning_effort"], "max");
}

#[test]
fn glimmer_pins_a_target_drafter_and_optional_vision_with_a_usage_notice() {
    let path = std::path::Path::new(env!("CARGO_MANIFEST_DIR"))
        .join("../../runtime/components/base/framework/ml/catalog.json");
    let catalog = Catalog::parse(&std::fs::read_to_string(path).unwrap(), "framework").unwrap();
    for (id, target, draft, vision, bytes) in [
        (
            "muse-glimmer-1.5-30b-int4",
            "INT4-Q4_K",
            "INT4-Q4_K",
            "INT4",
            15_686_273_440 + 1_883_980_192,
        ),
        (
            "muse-glimmer-1.5-30b-gsq-rco-iq3_xxs",
            "GSQ-RCO-IQ3_XXS",
            "Q4_K",
            "BF16",
            12_627_774_976 + 1_645_665_280,
        ),
    ] {
        let m = catalog.get(id).expect("Glimmer");
        assert_eq!(m.comparison_group.as_deref(), Some("muse-glimmer-1.5-30b"));
        assert_eq!(m.download_bytes(), bytes);
        assert_eq!(m.files.len(), 2);
        assert_eq!(m.files[0].path, format!("Muse-Glimmer-1.5-30B-{target}.gguf"));
        assert_eq!(m.files[1].path, format!("dflash-Muse-Glimmer-1.5-30B-{draft}.gguf"));
        assert_eq!(
            m.vision.as_ref().unwrap().path,
            format!("mmproj-Muse-Glimmer-1.5-30B-{vision}.gguf")
        );
        assert!(m.notice.as_deref().unwrap().contains("USAGE_POLICY.md"));
        let levels = &m.agent.as_ref().unwrap().reasoning;
        assert_eq!(levels["none"]["reasoning_effort"], "low");
        assert_eq!(levels["medium"]["reasoning_effort"], "medium");
        assert_eq!(levels["max"]["reasoning_effort"], "xhigh");
        assert_eq!(m.settings["drafts"], 15);
        assert_eq!(m.settings["kv_cache"], "auto");
    }
}

/// A model's `gpu_working_mb` is what admission charges a GPU only up to its `working_memory_mb`: one above it would be
/// charged too little, and its calls run out of memory beside another model.
#[test]
fn no_framework_model_asks_more_of_a_gpu_than_its_working_memory() {
    let path = std::path::Path::new(env!("CARGO_MANIFEST_DIR"))
        .join("../../runtime/components/base/framework/ml/catalog.json");
    let catalog: serde_json::Value = serde_json::from_slice(&std::fs::read(path).expect("read")).expect("JSON");
    let models = catalog["models"].as_array().expect("models");
    for model in models {
        let on_gpu = model["settings"]["gpu_working_mb"].as_u64().unwrap_or(0);
        let whole = model["working_memory_mb"].as_u64().unwrap_or(256);
        assert!(on_gpu <= whole, "{}: {on_gpu} MB of {whole}", model["id"]);
    }
    assert!(models.iter().any(|m| m["settings"]["gpu_working_mb"].is_u64()));
}

#[test]
fn hugging_faces_files_move_to_the_download_endpoint_and_no_others() {
    let weights = serde_json::json!({"path": "a/model.gguf", "sha256": SHA, "size": 9});
    let own = "https://models.example/huggingface.co/config.json";
    let near = "https://huggingface.community/config.json";
    let text = serde_json::json!({"format": 1, "models": [entry("m", serde_json::json!({
        "mode": "chat",
        "embedding": null,
        "vision": {"path": "mmproj.gguf", "sha256": SHA, "size": 9},
        "files": [weights, {"path": "own.json", "url": own, "sha256": SHA, "size": 9},
                  {"path": "near.json", "url": near, "sha256": SHA, "size": 9}],
    }))]});
    let mut catalog = Catalog::default();
    catalog.add(&text.to_string(), "test").unwrap();
    assert_eq!(catalog.models.len(), 1, "{catalog:?}");
    // a proxy's address may have a path of its own
    catalog.download_endpoint("https://proxy.example/api/hf");
    let model = &catalog.models[0];
    let at = |path: &str| format!("https://proxy.example/api/hf/Qwen/Qwen3-Embedding-0.6B/resolve/{REV}/{path}");
    assert_eq!(model.files[0].url, at("a/model.gguf"));
    assert_eq!(model.files[1].url, own);
    assert_eq!(model.files[2].url, near);
    assert_eq!(model.of_vision().unwrap().files[0].url, at("mmproj.gguf"));
    assert_eq!(model.files[0].sha256, SHA);
}
