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

//! Opt-in (plans/archive/Machine-Learning.md §2.11, docs/ai/Gateway.md "Chat on the built-in engine"): Qwen3-1.7B Q8_0
//! on the built-in engine answers the gateway's `/chat/completions` as an OpenAI client asks it, whole, streamed, with
//! a tool call and with a required one (told in the system message, held by the grammar), and a conversation's next
//! turn reuses its key/value cache while another conversation does not: the request bodies are the JSON a client sends,
//! through the gateway's front door (`serve`, with a key), the model's GGUF in the main checkout's
//! `runtime/models/qwen3-1.7b-q8_0`.
//! `cargo test -p moqui-llm --features ml --lib local::engine::real_gateway -- --ignored --nocapture`.

use std::sync::Arc;
use std::time::Instant;

use serde_json::Value as Json;

use super::{BuiltIn, MlSettings, Sources};
use crate::gateway::{serve, Answer, Held, HttpRequest, Reply, Respond};
use crate::provider::CancelToken;
use moqui_core::context::ExecutionContextFactory;
use moqui_lib::object::Value;
use moqui_ml::session::EngineHooks;
use moqui_ml_meta::store::{Fetch, Sink};

struct NoFetch;

impl Fetch for NoFetch {
    fn get(&self, url: &str, _offset: u64, _sink: &mut dyn Sink) -> Result<(), String> {
        Err(format!("{url}: no downloads in this test"))
    }
}

/// What a call answered: a whole reply, or the stream's text.
#[derive(Default)]
struct Kept {
    reply: Option<Reply>,
    stream: String,
    gone: CancelToken,
}

impl Respond for Kept {
    fn reply(&mut self, reply: Reply) {
        self.reply = Some(reply);
    }
    fn start(&mut self) -> bool {
        true
    }
    fn send(&mut self, text: &str, _deadline: Instant) -> bool {
        self.stream.push_str(text);
        true
    }
    fn start_bytes(&mut self, _content_type: &str) -> bool {
        true
    }
    fn send_bytes(&mut self, bytes: &[u8], _deadline: Instant) -> bool {
        self.stream.push_str(&String::from_utf8_lossy(bytes));
        true
    }
    fn fail_bytes(&mut self) {}
    fn gone(&self) -> CancelToken {
        self.gone.clone()
    }
}

#[test]
#[ignore = "needs runtime/models/qwen3-1.7b-q8_0 (opt-in, a release build is faster)"]
fn qwen3_1_7b_answers_the_gateways_chat_completions() {
    let runtime = super::real_chat::runtime_with_models();
    let conf = r#"<moqui-conf><llm-facade enabled="true">
            <endpoint id="local" protocol="local" local="true"/>
            <model id="small" endpoint="local" name="qwen3-1.7b-q8_0"/>
            <gateway enabled="true" require-client="false"><alias name="qwen" model="small"/></gateway>
        </llm-facade></moqui-conf>"#;
    let ctx = ExecutionContextFactory::test_context_with_components(
        conf,
        moqui_core::service::ServicePools::idle(),
        moqui_core::context::framework_dir(),
        Vec::new(),
    );
    let facade = moqui_core::testing::open();
    ctx.factory().set_entity(facade.clone());
    let _entered = ctx.enter();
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
    let scratch = std::env::temp_dir().join(format!("moqui-llm-real-gateway-{}", std::process::id()));
    let sources = Sources::new(&moqui_core::context::framework_dir(), &[], scratch);
    let fetch: Arc<dyn Fetch + Send + Sync> = Arc::new(NoFetch);
    let engine = BuiltIn::new(
        &settings,
        sources,
        move |_| fetch,
        Some(crate::local::remote::in_process::in_process(EngineHooks::default())),
    );
    if crate::local::set_engine(Box::new(engine)).is_err() {
        println!("an engine of this process's other real-model test is used");
    }
    for (entity, fields) in [
        (
            "moqui.security.UserAccount",
            &[("userId", "RG_ANN"), ("username", "ann.real")][..],
        ),
        ("moqui.security.UserGroup", &[("userGroupId", "RG_USERS")][..]),
        (
            "moqui.security.UserGroupMember",
            &[("userGroupId", "RG_USERS"), ("userId", "RG_ANN")][..],
        ),
        (
            "moqui.security.UserGroupPermission",
            &[("userGroupId", "RG_USERS"), ("userPermissionId", "LlmGatewayUse")][..],
        ),
    ] {
        let mut row = facade.make_value(entity).unwrap();
        for (name, text) in fields {
            row.set(*name, Value::string(*text));
        }
        if entity.ends_with("Member") || entity.ends_with("Permission") {
            row.set("fromDate", moqui_core::user::now_value());
        }
        row.create(&facade).unwrap();
    }
    moqui_core::user::internal_login_user("ann.real").unwrap();
    let key = moqui_core::user::get_login_key(None).unwrap();
    moqui_core::user::logout().unwrap();
    let factory = Arc::clone(ctx.factory());
    // the body as a client sends it: `curl -H "Authorization: Bearer $KEY" -d '...' .../llm/v1/chat/completions`
    let post = |body: &str| -> Kept {
        let request = HttpRequest {
            method: "POST".to_string(),
            path: "/chat/completions".to_string(),
            headers: vec![
                ("authorization".to_string(), format!("Bearer {key}")),
                ("content-type".to_string(), "application/json".to_string()),
            ],
            body: body.as_bytes().to_vec(),
            secure: true,
            client_ip: "127.0.0.1".to_string(),
            ..HttpRequest::default()
        };
        let open = |_: &str| -> Result<Held, Reply> { Ok(Box::new(())) };
        let answer = serve(&factory, &request, &open);
        let _ = moqui_core::user::logout();
        match answer {
            Answer::Reply(reply) => Kept {
                reply: Some(reply),
                ..Kept::default()
            },
            Answer::Later { held, work } => std::thread::spawn(move || {
                let _held = held;
                let mut kept = Kept::default();
                work(&mut kept);
                kept
            })
            .join()
            .unwrap(),
        }
    };

    let started = Instant::now();
    let kept = post(
        r#"{"model": "qwen", "temperature": 0, "max_tokens": 64, "messages": [
            {"role": "system", "content": "Answer in one short sentence."},
            {"role": "user", "content": "What is the capital of France?"}]}"#,
    );
    let reply = kept.reply.expect("a whole reply");
    println!("whole in {:?}: {} {}", started.elapsed(), reply.status, reply.body);
    let body: Json = serde_json::from_str(&reply.body).unwrap();
    assert_eq!(reply.status, 200);
    assert!(
        body["choices"][0]["message"]["content"]
            .as_str()
            .unwrap()
            .contains("Paris"),
        "{body}"
    );

    let started = Instant::now();
    let kept = post(
        r#"{"model": "qwen", "stream": true, "stream_options": {"include_usage": true}, "temperature": 0,
            "max_tokens": 64, "messages": [{"role": "user", "content": "Name three primary colors, comma separated."}]}"#,
    );
    assert!(kept.reply.is_none(), "{:?}", kept.reply);
    println!("streamed in {:?}:\n{}", started.elapsed(), kept.stream);
    let mut text = String::new();
    let mut usage = Json::Null;
    for data in kept.stream.lines().filter_map(|line| line.strip_prefix("data: ")) {
        let Ok(chunk) = serde_json::from_str::<Json>(data) else {
            continue;
        };
        if let Some(delta) = chunk["choices"][0]["delta"]["content"].as_str() {
            text.push_str(delta);
        }
        if !chunk["usage"].is_null() {
            usage = chunk["usage"].clone();
        }
    }
    println!("streamed text: {text:?}, usage {usage}");
    assert!(
        text.to_lowercase().contains("red") || text.to_lowercase().contains("blue"),
        "{text}"
    );
    assert!(
        usage["completion_tokens"].as_u64().is_some_and(|tokens| tokens > 0),
        "{usage}"
    );
    assert!(kept.stream.trim_end().ends_with("data: [DONE]"));

    let started = Instant::now();
    let kept = post(
        r#"{"model": "qwen", "temperature": 0, "max_tokens": 128, "messages": [
            {"role": "user", "content": "What's the weather in Paris right now?"}],
            "tools": [{"type": "function", "function": {"name": "get_weather",
                "description": "The current weather of a city",
                "parameters": {"type": "object", "properties": {"city": {"type": "string"}}, "required": ["city"]}}}]}"#,
    );
    let reply = kept.reply.expect("a whole reply");
    println!("tool call in {:?}: {}", started.elapsed(), reply.body);
    let body: Json = serde_json::from_str(&reply.body).unwrap();
    let choice = &body["choices"][0];
    assert_eq!(choice["finish_reason"], "tool_calls", "{body}");
    let call = &choice["message"]["tool_calls"][0]["function"];
    assert_eq!(call["name"], "get_weather");
    let arguments: Json = serde_json::from_str(call["arguments"].as_str().unwrap()).unwrap();
    assert!(arguments["city"].as_str().unwrap().contains("Paris"), "{arguments}");

    // a required call: the function told in the system message (no `<tool_call>` format in the template), the reply
    // held to its JSON by the grammar
    let started = Instant::now();
    let kept = post(
        r#"{"model": "qwen", "temperature": 0, "max_tokens": 128, "messages": [
            {"role": "user", "content": "I am flying to Rome tomorrow."}],
            "tool_choice": {"type": "function", "function": {"name": "get_weather"}},
            "tools": [{"type": "function", "function": {"name": "get_weather",
                "description": "The current weather of a city",
                "parameters": {"type": "object", "properties": {"city": {"type": "string"}}, "required": ["city"]}}}]}"#,
    );
    let reply = kept.reply.expect("a whole reply");
    println!("required call in {:?}: {}", started.elapsed(), reply.body);
    let body: Json = serde_json::from_str(&reply.body).unwrap();
    let call = &body["choices"][0]["message"]["tool_calls"][0]["function"];
    assert_eq!(call["name"], "get_weather", "{body}");
    let arguments: Json = serde_json::from_str(call["arguments"].as_str().unwrap()).unwrap();
    assert!(arguments["city"].as_str().unwrap().contains("Rome"), "{arguments}");

    // the key/value cache per conversation: the first conversation's next turn reuses it, another conversation (the same
    // system message, another question) does not
    let cached = |body: &str| -> u64 {
        let reply = post(body).reply.expect("a whole reply");
        let body: Json = serde_json::from_str(&reply.body).unwrap();
        println!("usage {}", body["usage"]);
        body["usage"]["prompt_tokens_details"]["cached_tokens"]
            .as_u64()
            .unwrap()
    };
    let next = cached(
        r#"{"model": "qwen", "temperature": 0, "max_tokens": 32, "messages": [
            {"role": "system", "content": "Answer in one short sentence."},
            {"role": "user", "content": "What is the capital of France?"},
            {"role": "assistant", "content": "The capital of France is Paris."},
            {"role": "user", "content": "And of Italy?"}]}"#,
    );
    assert!(next > 0, "the conversation's next turn: {next}");
    let other = cached(
        r#"{"model": "qwen", "temperature": 0, "max_tokens": 32, "messages": [
            {"role": "system", "content": "Answer in one short sentence."},
            {"role": "user", "content": "What is the capital of Spain?"}]}"#,
    );
    assert_eq!(other, 0, "another conversation");
}
