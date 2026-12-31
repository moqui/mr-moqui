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

//! Opt-in (plans/archive/Machine-Learning.md §2.11, M11): Qwen3-1.7B Q8_0 on the built-in engine answers the `title`
//! and
//! `summarize` features through their bindings, as the server runs them: the framework's catalog and `ml/chat.js`, the
//! model's GGUF in the main checkout's `runtime/models/qwen3-1.7b-q8_0`, and the facade's `local` protocol.
//! `cargo test -p moqui-llm --features ml --lib local::engine::real_chat -- --ignored --nocapture`.

use std::path::PathBuf;
use std::sync::Arc;
use std::time::Instant;

use super::{BuiltIn, MlSettings, Sources};
use crate::provider::{self, CallOptions, Message, ModelRequest};
use crate::usage::CallSource;
use moqui_core::context::ExecutionContextFactory;
use moqui_ml::session::EngineHooks;
use moqui_ml_meta::store::{Fetch, Sink};

/// No downloads here: the files are in the store already.
pub(super) struct NoFetch;

impl Fetch for NoFetch {
    fn get(&self, url: &str, _offset: u64, _sink: &mut dyn Sink) -> Result<(), String> {
        Err(format!("{url}: no downloads in this test"))
    }
}

/// The main checkout's `runtime` (a worktree has no models of its own).
pub(super) fn runtime_with_models() -> PathBuf {
    let mut dir = PathBuf::from(env!("CARGO_MANIFEST_DIR"));
    loop {
        if dir.join("runtime/models/qwen3-1.7b-q8_0").exists() {
            return dir.join("runtime");
        }
        assert!(dir.pop(), "no runtime/models/qwen3-1.7b-q8_0 above the crate");
    }
}

#[test]
#[ignore = "needs runtime/models/qwen3-1.7b-q8_0 (opt-in, a release build is faster)"]
fn qwen3_1_7b_answers_title_and_summarize_through_their_bindings() {
    let runtime = runtime_with_models();
    let conf = r#"<moqui-conf><llm-facade>
            <endpoint id="local" protocol="local" local="true"/>
            <model id="small" endpoint="local" name="qwen3-1.7b-q8_0" context-window="8192"/>
            <bind feature="title" model="small" reasoning="none"/>
            <bind feature="summarize" model="small" reasoning="none"/>
        </llm-facade></moqui-conf>"#;
    let ctx = ExecutionContextFactory::test_context_with_components(
        conf,
        moqui_core::service::ServicePools::idle(),
        moqui_core::context::framework_dir(),
        Vec::new(),
    );
    let facade = moqui_core::testing::open();
    facade.assume_db_tables();
    ctx.factory().set_entity(facade.clone());
    let settings = MlSettings::read(&runtime, |name| {
        match name {
            "models-location" => "models",
            "download" => "never",
            "max-concurrent" => "2",
            "idle-unload-minutes" => "5",
            _ => "",
        }
        .to_string()
    });
    let scratch = std::env::temp_dir().join(format!("moqui-llm-real-chat-{}", std::process::id()));
    let sources = Sources::new(&moqui_core::context::framework_dir(), &[], scratch);
    let fetch: Arc<dyn Fetch + Send + Sync> = Arc::new(NoFetch);
    let engine = BuiltIn::new(
        &settings,
        sources,
        move |_| fetch,
        Some(crate::local::remote::in_process::in_process(EngineHooks::default())),
    );
    assert!(
        crate::local::set_engine(Box::new(engine)).is_ok(),
        "another engine is registered in this process: run this test alone"
    );

    let llm = crate::facade(ctx.factory());
    let target = llm.resolve_feature(&facade, "title").expect("the title binding");
    let context = crate::provider::reported::read_local(&target.model).expect("the context reported");
    println!("reported context: {} ({})", context.tokens, context.source);
    assert_eq!(context.tokens, 8192, "the catalog's max_tokens under the file's 40960");

    let conversation = "User: Our team keeps missing the Thursday deploy because the staging database runs out of \
        disk during the migration tests.\nAssistant: Move the migration tests to a fresh database each run and add a \
        disk alarm at 80 percent.";
    let request = ModelRequest {
        system: vec![
            "Write a short title (at most 6 words) for this conversation. Answer with the title only.".to_string(),
        ],
        history: vec![Message::user(conversation)],
        max_output: Some(32),
        ..ModelRequest::default()
    };
    let started = Instant::now();
    let reply = provider::call(&target, &request, &mut CallOptions::new(CallSource::Test));
    println!(
        "title in {:?}: {:?} ({:?}, {:?})",
        started.elapsed(),
        reply.text,
        reply.finish,
        reply.usage
    );
    let title = reply.text.trim().to_lowercase();
    assert!(!title.is_empty() && title.split_whitespace().count() <= 10, "{title}");
    assert!(
        ["deploy", "database", "disk", "migration", "staging"]
            .iter()
            .any(|word| title.contains(word)),
        "an off-topic title: {title}"
    );

    let started = Instant::now();
    let summary = crate::ai_task::summarize(ctx.factory(), &facade, conversation, Some(40), true).expect("summarize");
    println!("summary in {:?}: {summary}", started.elapsed());
    let lower = summary.to_lowercase();
    assert!(
        lower.contains("disk") || lower.contains("database") || lower.contains("migration"),
        "{summary}"
    );
}

/// Opt-in (plans/archive/Qwen4-Local.md §5): Qwen4-35B-A3B on the built-in engine answers through a binding as the server runs
/// it: the framework's catalog entry, `ml/qwen4.js` over `ec.ml.Qwen4`, admitted as a model that places itself, on
/// `cuda:0` (and a second GPU where there is one), its files in the main checkout's
/// `runtime/models/qwen4-35b-a3b-ud-q4_k_xl/UD-Q4_K_XL` (the store may be a link to a directory holding that folder;
/// the files resolve inside it, so hard links rather than links to them).
/// `cargo test -p moqui-llm --release --features ml,moqui-ml/cuda --lib local::engine::real_chat::qwen4 -- --ignored
/// --nocapture`.
#[test]
#[ignore = "needs runtime/models/qwen4-35b-a3b-ud-q4_k_xl and a CUDA build with GPUs (opt-in, release)"]
fn qwen4_answers_through_its_binding() {
    let runtime = runtime_with_models();
    assert!(
        runtime.join("models/qwen4-35b-a3b-ud-q4_k_xl").exists(),
        "runtime/models/qwen4-35b-a3b-ud-q4_k_xl"
    );
    let conf = r#"<moqui-conf><llm-facade>
            <endpoint id="local" protocol="local" local="true"/>
            <model id="large" endpoint="local" name="qwen4-35b-a3b-ud-q4_k_xl" context-window="131072"/>
            <bind feature="title" model="large" reasoning="none"/>
        </llm-facade></moqui-conf>"#;
    let ctx = ExecutionContextFactory::test_context_with_components(
        conf,
        moqui_core::service::ServicePools::idle(),
        moqui_core::context::framework_dir(),
        Vec::new(),
    );
    let facade = moqui_core::testing::open();
    facade.assume_db_tables();
    ctx.factory().set_entity(facade.clone());
    let settings = MlSettings::read(&runtime, |name| {
        match name {
            "models-location" => "models",
            "download" => "never",
            "device" => "cuda:0",
            "max-concurrent" => "1",
            "idle-unload-minutes" => "5",
            _ => "",
        }
        .to_string()
    });
    let scratch = std::env::temp_dir().join(format!("moqui-llm-real-qwen4-{}", std::process::id()));
    let sources = Sources::new(&moqui_core::context::framework_dir(), &[], scratch);
    let fetch: Arc<dyn Fetch + Send + Sync> = Arc::new(NoFetch);
    let engine = BuiltIn::new(
        &settings,
        sources,
        move |_| fetch,
        Some(crate::local::remote::in_process::in_process(EngineHooks::default())),
    );
    assert!(
        crate::local::set_engine(Box::new(engine)).is_ok(),
        "another engine is registered in this process: run this test alone"
    );

    let llm = crate::facade(ctx.factory());
    let target = llm.resolve_feature(&facade, "title").expect("the title binding");
    let started = Instant::now();
    let context = crate::provider::reported::read_local(&target.model).expect("the context reported");
    println!(
        "reported context in {:?}: {} ({})",
        started.elapsed(),
        context.tokens,
        context.source
    );
    assert_eq!(context.tokens, 131072, "the catalog's max_tokens");

    let conversation = "User: Our team keeps missing the Thursday deploy because the staging database runs out of \
        disk during the migration tests.\nAssistant: Move the migration tests to a fresh database each run and add a \
        disk alarm at 80 percent.";
    let request = ModelRequest {
        system: vec![
            "Write a short title (at most 6 words) for this conversation. Answer with the title only.".to_string(),
        ],
        history: vec![Message::user(conversation)],
        max_output: Some(32),
        ..ModelRequest::default()
    };
    let started = Instant::now();
    let reply = provider::call(&target, &request, &mut CallOptions::new(CallSource::Test));
    println!(
        "title in {:?}: {:?} ({:?}, {:?})",
        started.elapsed(),
        reply.text,
        reply.finish,
        reply.usage
    );
    let title = reply.text.trim().to_lowercase();
    assert!(!title.is_empty() && title.split_whitespace().count() <= 10, "{title}");
    assert!(
        ["deploy", "database", "disk", "migration", "staging"]
            .iter()
            .any(|word| title.contains(word)),
        "an off-topic title: {title}"
    );
}
