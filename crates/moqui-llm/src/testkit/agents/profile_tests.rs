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

//! Seeds in a live agent evaluation. The model row is temporary even with an existing settings patch.

use super::*;

#[test]
fn the_native_chat_scripts_that_use_the_evaluation_seed_are_recognized_by_catalog_id() {
    let file = moqui_core::testing::framework_dir().join("ml/catalog.json");
    let catalog: Json = serde_json::from_slice(&std::fs::read(file).unwrap()).unwrap();
    for entry in catalog["models"].as_array().unwrap() {
        let id = entry["id"].as_str().unwrap();
        let model = ModelConf::new("any-profile", "local", id);
        let seeded = matches!(
            entry["script"].as_str(),
            Some(
                "component://framework/ml/glimmer.js"
                    | "component://framework/ml/qwen4.js"
                    | "component://framework/ml/nemochonk.js"
            )
        );
        assert_eq!(SeedBase::for_model(ProtocolId::Local, &model).is_some(), seeded, "{id}");
    }
}

#[test]
fn qwen4_uses_the_run_seed_even_with_a_level_patch_and_restores_its_model_row() {
    const CONF: &str = r#"<moqui-conf><llm-facade>
        <endpoint id="local" protocol="local" local="true"/>
        <model id="custom" endpoint="local" name="qwen4-35b-a3b-gsq-rco-iq3_s">
            <reasoning level="none">{"seed":33,"reasoning_effort":"off"}</reasoning>
        </model>
    </llm-facade></moqui-conf>"#;
    moqui_core::script::clear_context_stack();
    let context = ExecutionContextFactory::test_context_with_conf(CONF);
    let factory = context.factory();
    let facade = moqui_core::testing::open();
    factory.set_entity(facade.clone());
    put(
        &facade,
        MODEL,
        &[
            ("modelId", "custom"),
            ("apiConfigJson", r#"{"seed":42,"temperature":0.7}"#),
            ("reasoningJson", r#"{"high":{"reasoning_effort":"high"}}"#),
        ],
        false,
    )
    .unwrap();
    let llm = crate::facade(factory);
    let read = || llm.registry(&facade).models["custom"].conf.clone();
    let original = read();
    let base = SeedBase::for_model(ProtocolId::Local, &original).unwrap();
    let mut rows = Rows::default();
    for seed in [0, 7, 8, 9, u64::from(u32::MAX)] {
        rows.seed(factory, "custom", &base, seed).unwrap();
        let model = read();
        assert_eq!(model.api_config.unwrap(), json!({"seed":seed,"temperature":0.7}));
        assert_eq!(
            model.reasoning[&ReasoningLevel::None],
            json!({"reasoning_effort":"off"})
        );
        assert_eq!(
            model.reasoning[&ReasoningLevel::High],
            json!({"reasoning_effort":"high"})
        );
    }
    assert!(rows.seed(factory, "custom", &base, u64::from(u32::MAX) + 1).is_err());
    rows.restore(factory);
    assert_eq!(read().api_config, original.api_config);
    assert_eq!(read().reasoning, original.reasoning);
}

#[test]
fn native_glimmer_evaluation_seeds_replace_only_the_run_seed() {
    let mut model = ModelConf::new("any-profile", "local", "muse-glimmer-1.5-30b-int4");
    model.api_config = Some(json!({"top_p": 0.95, "top_k": 64, "seed": 42}));
    let base = SeedBase::for_model(ProtocolId::Local, &model).unwrap();
    for seed in [0, 7, 8, 9, u64::from(u32::MAX)] {
        assert_eq!(
            base.options_for(seed).unwrap(),
            json!({"top_p": 0.95, "top_k": 64, "seed": seed})
        );
    }
    assert!(base.options_for(u64::from(u32::MAX) + 1).is_err());
    assert_eq!(model.api_config.as_ref().unwrap()["seed"], 42);
    model.name = "muse-glimmer-1.5-30b-gsq-rco-iq3_xxs".to_string();
    let das = SeedBase::for_model(ProtocolId::Local, &model).unwrap();
    assert_eq!(das.options_for(7).unwrap(), base.options_for(7).unwrap());
    assert!(das.options_for(u64::from(u32::MAX) + 1).is_err());
    model.name = "another-script".to_string();
    assert!(SeedBase::for_model(ProtocolId::Local, &model).is_none());
    let remote = SeedBase::for_model(ProtocolId::ChatCompletions, &model).unwrap();
    assert_eq!(remote.options_for(u64::MAX).unwrap()["seed"], u64::MAX);
}
