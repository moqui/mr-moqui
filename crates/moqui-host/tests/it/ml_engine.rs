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

//! The built-in engine in a booted server (plans/archive/Machine-Learning.md §2.2, §2.5, §2.6; M5a): a component of the
//! test's own lists a tiny embedder in its `ml/catalog.json` (a plain JavaScript script, and one small `config.json` as
//! its only file, already in the gate's store), `LlmModel` and `LlmFeatureBinding` rows bind `embed` to it on the local
//! endpoint, and embeddings come back through the facade and through Semantic Find's embedder. A catalog model whose
//! files are not in the store answers not downloaded, and the readiness check names its feature.
//!
//! An opt-in test (`--ignored`) binds `transcribe` to the framework's Qwen3-ASR with `ml@models-location` at the
//! checkout's `runtime/models` and transcribes an Ogg Opus file through `SpeechServices.transcribe#Audio`.

#![cfg(all(unix, feature = "embedded-postgres", feature = "axum", feature = "ml"))]

use std::sync::Arc;

use moqui_core::search::semantic::Embedder;
use moqui_lib::object::Value;
use sha2::{Digest, Sha256};

use crate::common::start_with_files;

const CONFIG: &str = r#"{"hidden_size": 4}"#;

const COMPONENT: &str = r#"<component name="mltest" version="1.0.0"/>"#;

const EMBED: &str = r"
function load(weights, conf) {
  if (!weights.files['config.json']) throw new Error('no config.json');
  return {dims: conf.dims};
}
function embed(model, texts, opts) {
  return texts.map((t) => {
    const v = new Float32Array(model.dims);
    for (const word of t.toLowerCase().split(/\W+/)) if (word) v[word.length % model.dims] += 1;
    return v;
  });
}
;({load, embed})
";

const DATA: &str = r#"<entity-facade-xml type="seed">
    <moqui.llm.LlmModel modelId="ml-embed" llmEndpointId="local" providerModel="tiny-embed"/>
    <moqui.llm.LlmModel modelId="ml-classify" llmEndpointId="local" providerModel="tiny-classify"/>
    <moqui.llm.LlmFeatureBinding featureId="embed" modelId="ml-embed" reasoningLevel="none"/>
    <moqui.llm.LlmFeatureBinding featureId="classify" modelId="ml-classify" reasoningLevel="none"/>
</entity-facade-xml>"#;

fn catalog() -> String {
    let sha: String = Sha256::digest(CONFIG.as_bytes())
        .iter()
        .map(|byte| format!("{byte:02x}"))
        .collect();
    let entry = |id: &str, mode: &str, extra: &str| {
        format!(
            r#"{{"id": "{id}", "mode": "{mode}", "script": "component://mltest/ml/tiny_embed.js", "settings": {{"dims": 4}},
            "files": [{{"path": "config.json", "url": "https://models.example/{id}/config.json", "sha256": "{sha}",
            "size": {}}}], "licence": {{"code": "CC0-1.0", "weights": "CC0-1.0"}}, "attribution": "Test models",
            "working_memory_mb": 1{extra}}}"#,
            CONFIG.len()
        )
    };
    format!(
        r#"{{"format": 1, "models": [{}, {}]}}"#,
        entry("tiny-embed", "embed", r#", "embedding": {"dims": 4}"#),
        entry("tiny-classify", "classify", "")
    )
}

#[test]
fn a_feature_bound_to_a_catalog_model_on_the_local_endpoint_runs_on_the_built_in_engine() {
    if !crate::common::own_process() {
        return;
    }
    // the engine runs in the helper: this workspace's build of it (a test's executable is not beside the server's), set
    // for this test's own process before its server starts
    #[cfg(feature = "ml")]
    match moqui_llm::local::remote::built_helper() {
        Some(helper) => std::env::set_var("moqui_conf__ml__helper", helper),
        None => {
            eprintln!(
                "passed over: no moqui-ml-helper built (cargo build -p moqui-ml-helper, or name it in MOQUI_ML_HELPER)"
            );
            return;
        }
    }
    let catalog = catalog();
    let files = [
        ("components/addon/mltest/component.xml", COMPONENT),
        ("components/addon/mltest/ml/catalog.json", catalog.as_str()),
        ("components/addon/mltest/ml/tiny_embed.js", EMBED),
        // the embedder's one file is in the store (ml@models-location, models/ in the runtime); the classifier's is not
        ("models/tiny-embed/config.json", CONFIG),
    ];
    let gate = start_with_files("ml-engine", Some(DATA), &[], &files);
    let factory = Arc::clone(gate.server.factory());
    let context = factory.new_context();
    let _entered = context.enter();
    moqui_core::user::internal_login_user("john.doe").unwrap();
    let facade = factory.entity().unwrap();
    let llm = moqui_llm::facade(&factory);

    // the facade: the embed binding goes to the built-in engine, which runs the component's script
    let embedder = llm.resolve_feature(&facade, "embed").unwrap();
    assert_eq!(embedder.endpoint.protocol.as_str(), "local");
    let texts = ["open orders".to_string(), "the weather today".to_string()];
    let vectors = llm.embed(&facade, &embedder, &texts, None).unwrap();
    assert_eq!(vectors, [vec![1.0, 0.0, 1.0, 0.0], vec![0.0, 1.0, 0.0, 2.0]]);

    // Semantic Find's embedder (search-facade semantic embedder="llm") on the same binding
    let semantic = moqui_llm::embed::LlmEmbedder::for_factory(
        &factory,
        moqui_llm::embed::EmbedWith::Feature("embed".into()),
        None,
    )
    .unwrap();
    assert_eq!(semantic.model(), "llm:ml-embed/tiny-embed");
    assert_eq!(semantic.embed(&texts[..1]).unwrap(), [vec![1.0, 0.0, 1.0, 0.0]]);

    // a catalog model whose files are not here answers not downloaded (ml@download ask), and the call is logged
    let classifier = llm
        .resolve(
            &facade,
            &moqui_llm::registry::Want {
                model: Some("ml-classify"),
                ..moqui_llm::registry::Want::default()
            },
        )
        .unwrap();
    let local = moqui_llm::local::engine_for(&classifier.model).unwrap();
    let status = local.status(&classifier.model);
    assert!(status.built_in && !status.downloaded, "{status:?}");
    let refused = local
        .classify(
            &classifier.model,
            "x",
            &["a".to_string()],
            None,
            None,
            &moqui_llm::local::Call::within(std::time::Duration::from_secs(10)),
        )
        .unwrap_err();
    assert_eq!(refused.code(), "notDownloaded", "{refused}");
    assert!(
        refused.message().contains("moqui models fetch tiny-classify"),
        "{refused}"
    );
    assert!(local.status(&embedder.model).loaded, "the embedder stays loaded");

    // the readiness provider is registered, and names the feature whose model is not downloaded
    assert!(facade
        .find("moqui.server.ReadinessProvider")
        .unwrap()
        .eq("providerKey", Value::string(moqui_llm::local::readiness::PROVIDER))
        .disable_authz()
        .one()
        .unwrap()
        .is_some());
    let checks = moqui_llm::local::readiness::checks(&llm.registry(&facade));
    let states: Vec<(&str, &str, Option<&str>)> = checks
        .iter()
        .map(|check| (check.key.as_str(), check.state, check.reason))
        .collect();
    assert_eq!(
        states,
        [
            ("llm.localModels.classify", "warning", Some("NOT_DOWNLOADED")),
            ("llm.localModels.embed", "ready", None),
        ]
    );
}

const ASR_DATA: &str = r#"<entity-facade-xml type="seed">
    <moqui.llm.LlmModel modelId="ml-asr" llmEndpointId="local" providerModel="qwen3-asr-0.6b"/>
    <moqui.llm.LlmFeatureBinding featureId="transcribe" modelId="ml-asr" reasoningLevel="none"/>
</entity-facade-xml>"#;

/// The framework's speech to text model (`qwen3-asr-0.6b`, `ml/qwen3_asr.js`; plans §2.6, D32) bound to `transcribe`,
/// with `ml@models-location` at the checkout's `runtime/models`, through `SpeechServices.transcribe#Audio` on
/// moqui-ml's Ogg Opus fixture.
#[test]
#[ignore = "needs runtime/models/qwen3-asr-0.6b"]
fn transcribe_bound_to_the_framework_speech_model_runs_on_the_built_in_engine() {
    if !crate::common::own_process() {
        return;
    }
    let root = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("../..");
    let models = root
        .ancestors()
        .map(|dir| dir.join("runtime/models"))
        .find(|dir| dir.join("qwen3-asr-0.6b/model.safetensors").is_file())
        .expect("runtime/models/qwen3-asr-0.6b");
    let models = models.canonicalize().unwrap();
    let audio = std::fs::read(root.join("crates/moqui-ml/testdata/audio/fogg16k.opus")).unwrap();
    let gate = start_with_files(
        "ml-engine-asr",
        Some(ASR_DATA),
        &[("moqui_conf__ml__models_location", models.to_str().unwrap())],
        &[],
    );
    let factory = Arc::clone(gate.server.factory());
    let context = factory.new_context();
    let _entered = context.enter();
    moqui_core::user::internal_login_user("john.doe").unwrap();
    let parameters = std::collections::BTreeMap::from([
        ("audio".to_string(), Value::Bytes(audio)),
        ("mediaType".to_string(), Value::string("audio/ogg")),
        ("purpose".to_string(), Value::string("test")),
        ("timeoutSeconds".to_string(), Value::I32(300)),
    ]);
    let started = std::time::Instant::now();
    let out = moqui_core::service::call::sync("org.moqui.call.SpeechServices.transcribe#Audio", &parameters).unwrap();
    println!(
        "transcribe#Audio on qwen3-asr-0.6b: {:?} in {:?}",
        out,
        started.elapsed()
    );
    assert!(
        out.get("reasonCode").and_then(Value::as_str).is_none_or(str::is_empty),
        "{out:?}"
    );
    let text = out.get("text").and_then(Value::as_str).unwrap_or_default().to_string();
    assert!(text.to_lowercase().contains("phileas fogg lived"), "{text}");
}
