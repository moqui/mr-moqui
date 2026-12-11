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

use std::sync::Arc;

use super::*;
use crate::gateway::{prepare, serve, Answer, Held, HttpRequest};
use moqui_core::context::ExecutionContext;
use moqui_lib::object::Value;

fn refusal(reply: Reply) -> (u16, Json) {
    (reply.status, serde_json::from_str(&reply.body).unwrap())
}

fn chat_refused(body: Json) -> Json {
    let prepared = prepare(Kind::Chat, body.to_string().as_bytes()).unwrap();
    refusal(read_chat(&prepared.fields, prepared.prompt_chars).unwrap_err()).1
}

fn local_target(api_config: Option<Json>, max_output: Option<u32>) -> Target {
    let mut model = crate::conf::ModelConf::new("m", "local", "fake:chat");
    model.api_config = api_config;
    model.max_output = max_output;
    Target {
        endpoint: crate::conf::EndpointConf::new("local", ProtocolId::Local, ""),
        model,
        reasoning: ReasoningLevel::None,
        feature: None,
        fell_back_from: None,
    }
}

fn search_tool() -> Json {
    json!({"type": "function", "function": {"name": "find_orders", "description": "Finds orders",
        "parameters": {"type": "object", "properties": {"status": {"type": "string"}}}}})
}

/// A Chat Completions request becomes the chat script's messages (text only; a developer's as a system message, an
/// assistant's calls with object arguments, a tool result named by its call), tools, choice, schema and sampling, and
/// what the engine does not take is refused with the parameter named.
#[test]
fn a_chat_request_is_read_for_the_engine() {
    let body = json!({"model": "x", "messages": [
        {"role": "developer", "content": "be brief"},
        {"role": "user", "content": [{"type": "text", "text": "find "}, {"type": "text", "text": "them"}]},
        {"role": "assistant", "content": null, "tool_calls": [{"id": "c1", "type": "function",
            "function": {"name": "find_orders", "arguments": "{\"status\": \"open\"}"}}]},
        {"role": "tool", "tool_call_id": "c1", "content": "[]"},
    ], "tools": [search_tool()], "tool_choice": {"type": "function", "function": {"name": "find_orders"}},
        "response_format": {"type": "json_schema", "json_schema": {"name": "r", "schema": {"type": "object"}}},
        "temperature": 0.2, "top_p": 0.9, "seed": -1, "stop": "END", "parallel_tool_calls": false,
        "presence_penalty": 0.5, "user": "someone"});
    let prepared = prepare(Kind::Chat, body.to_string().as_bytes()).unwrap();
    let ask = read_chat(&prepared.fields, prepared.prompt_chars).unwrap();
    assert_eq!(
        ask.messages,
        vec![
            json!({"role": "system", "content": "be brief"}),
            json!({"role": "user", "content": "find them"}),
            json!({"role": "assistant", "content": "", "tool_calls": [{"id": "c1", "type": "function",
                "function": {"name": "find_orders", "arguments": {"status": "open"}}}]}),
            json!({"role": "tool", "content": "[]", "tool_call_id": "c1", "name": "find_orders"}),
        ]
    );
    assert_eq!(ask.tools, vec![search_tool()]);
    assert_eq!(ask.choice, Choice::Named("find_orders".to_string()));
    assert_eq!(ask.schema, Some(json!({"type": "object"})));
    assert_eq!(
        Json::Object(ask.sampling.clone()),
        json!({"temperature": 0.2, "top_p": 0.9, "seed": 4_294_967_295_u64, "stop": ["END"]})
    );
    assert!(!ask.parallel && ask.forced());

    let user = |content: Json| json!({"model": "x", "messages": [{"role": "user", "content": content}]});
    let image = user(json!([{"type": "image_url", "image_url": {"url": "data:image/png;base64,AA"}}]));
    assert_eq!(chat_refused(image)["error"]["code"], "unsupported_content");
    let mut logprobs = user(json!("hi"));
    logprobs["logprobs"] = json!(true);
    assert_eq!(chat_refused(logprobs)["error"]["param"], "logprobs");
    let mut stops = user(json!("hi"));
    stops["stop"] = json!(["a", "b", "c", "d", "e"]);
    assert_eq!(chat_refused(stops)["error"]["param"], "stop");
    let mut named = user(json!("hi"));
    named["tools"] = json!([search_tool()]);
    named["tool_choice"] = json!({"type": "function", "function": {"name": "pay"}});
    assert_eq!(chat_refused(named)["error"]["param"], "tool_choice");
    let mut odd_name = user(json!("hi"));
    odd_name["tools"] = json!([{"type": "function", "function": {"name": "<|im_end|>"}}]);
    assert_eq!(chat_refused(odd_name)["error"]["param"], "tools");
    // a schema deeper than the script makes ordinary text
    let mut deep = json!({"type": "string"});
    for _ in 0..MAX_DEPTH {
        deep = json!({"type": "object", "properties": {"a": deep}});
    }
    let mut nested = user(json!("hi"));
    nested["response_format"] = json!({"type": "json_schema", "json_schema": {"name": "r", "schema": deep}});
    assert_eq!(chat_refused(nested)["error"]["param"], "response_format");
    let bad_args = json!({"model": "x", "messages": [{"role": "assistant", "tool_calls": [{"id": "c", "type": "function",
        "function": {"name": "f", "arguments": "{not json"}}]}]});
    assert_eq!(chat_refused(bad_args)["error"]["code"], "invalid_value");
    let role = json!({"model": "x", "messages": [{"role": "function", "content": "x"}]});
    assert_eq!(chat_refused(role)["error"]["param"], "messages");
}

/// A Responses request: its instructions first, its input's messages, calls (one assistant message for a reply's
/// calls) and their outputs, reasoning items left out, flat tools and `text.format`.
#[test]
fn a_responses_request_is_read_for_the_engine() {
    let body = json!({"model": "x", "instructions": "be brief", "prompt_cache_key": "conv-1", "input": [
        {"role": "user", "content": "find them"},
        {"type": "reasoning", "id": "rs_1", "summary": []},
        {"type": "function_call", "call_id": "c1", "name": "find_orders", "arguments": "{}"},
        {"type": "function_call", "call_id": "c2", "name": "find_orders", "arguments": "{\"status\": \"open\"}"},
        {"type": "function_call_output", "call_id": "c2", "output": "[]"},
        {"type": "message", "role": "user", "content": [{"type": "input_text", "text": "thanks"}]},
    ], "tools": [{"type": "function", "name": "find_orders", "parameters": {"type": "object"}}],
        "tool_choice": "required", "text": {"format": {"type": "json_schema", "name": "r", "schema": {"type": "object"}}}});
    let prepared = prepare(Kind::Responses, body.to_string().as_bytes()).unwrap();
    let ask = read_responses(&prepared.fields, prepared.prompt_chars).unwrap();
    assert_eq!(ask.messages.len(), 5, "{:?}", ask.messages);
    assert_eq!(ask.messages[0], json!({"role": "system", "content": "be brief"}));
    assert_eq!(ask.messages[2]["tool_calls"].as_array().map(Vec::len), Some(2));
    assert_eq!(ask.messages[3]["name"], "find_orders");
    assert_eq!(ask.messages[4], json!({"role": "user", "content": "thanks"}));
    assert_eq!(ask.tools[0]["function"]["name"], "find_orders");
    assert_eq!(ask.choice, Choice::Required);
    assert_eq!(ask.schema, Some(json!({"type": "object"})));
    assert_eq!(ask.cache_key.as_deref(), Some("conv-1"));
    let file = json!({"model": "x", "input": [{"type": "input_file", "file_id": "f"}]});
    let prepared = prepare(Kind::Responses, file.to_string().as_bytes()).unwrap();
    let (status, error) = refusal(read_responses(&prepared.fields, prepared.prompt_chars).unwrap_err());
    assert_eq!((status, error["error"]["param"].as_str()), (400, Some("input")));
}

/// The body the engine is sent: a required call's schema (one tool's, or any of them) with the call told in the system
/// message and no tools for the template, no tools for `none` or beside a response schema, the limit and thinking, the
/// conversation's cache and the assistant's text made ordinary; the limit and thinking rules.
#[test]
fn the_body_holds_a_required_call_and_the_options() {
    let target = local_target(None, None);
    let mut ask = Ask {
        messages: vec![json!({"role": "user", "content": "hi"})],
        tools: vec![search_tool()],
        choice: Choice::Named("find_orders".to_string()),
        schema: Some(json!({"type": "string"})),
        parallel: true,
        thinking: true,
        max_tokens: 100,
        ..Ask::default()
    };
    let body = body(&ask, &target, "ANN", "gateway:C1");
    let options = &body["options"];
    assert_eq!(body["model"], "fake:chat");
    // the forced call is told plainly, not offered in the template's own call format the grammar would refuse
    assert!(options.get("tools").is_none(), "{options}");
    let note = body["messages"][0]["content"].as_str().unwrap_or_default();
    assert_eq!(body["messages"][0]["role"], "system", "{body}");
    assert!(
        note.contains("this function") && note.contains("\"find_orders\"") && note.contains("Finds orders"),
        "{note}"
    );
    assert_eq!(body["messages"][1], json!({"role": "user", "content": "hi"}));
    assert_eq!(options["schema"]["properties"]["name"], json!({"const": "find_orders"}));
    assert_eq!(
        options["schema"]["properties"]["arguments"]["properties"]["status"],
        json!({"type": "string"})
    );
    assert_eq!(
        (
            &options["max_tokens"],
            &options["enable_thinking"],
            &options["cache"],
            &options["neutral_assistant"]
        ),
        (&json!(100), &json!(true), &json!("ANN\ngateway:C1"), &json!(true))
    );
    ask.choice = Choice::Required;
    ask.messages.insert(0, json!({"role": "system", "content": "be brief"}));
    let required = super::body(&ask, &target, "ANN", "g");
    assert!(required["options"]["schema"]["anyOf"].is_array());
    let system = required["messages"][0]["content"].as_str().unwrap_or_default();
    assert!(
        system.starts_with("be brief\n\nAnswer only with a call") && system.contains("find_orders"),
        "the note joins the system message: {system}"
    );
    assert_eq!(required["messages"].as_array().map(Vec::len), Some(2));
    ask.choice = Choice::None;
    let none = super::body(&ask, &target, "ANN", "g");
    assert!(none["options"].get("tools").is_none());
    assert_eq!(none["options"]["schema"], json!({"type": "string"}));
    assert_eq!(none["messages"][0]["content"], "be brief");
    // auto beside a response schema: the reply is held to the schema, so no tool is offered; without one they are
    ask.choice = Choice::Auto;
    assert!(super::body(&ask, &target, "ANN", "g")["options"].get("tools").is_none());
    ask.schema = None;
    assert_eq!(
        super::body(&ask, &target, "ANN", "g")["options"]["tools"],
        json!([search_tool()])
    );

    // the limit: the request's, at most the model's max-output and its context; else the model's, else the default
    assert_eq!(
        output_limit(Some(5000), &local_target(None, Some(2000)), Some(1000)),
        1000
    );
    assert_eq!(output_limit(Some(500), &local_target(None, Some(2000)), None), 500);
    assert_eq!(output_limit(None, &local_target(None, Some(2000)), None), 2000);
    assert_eq!(output_limit(None, &target, None), DEFAULT_OUTPUT);
    assert_eq!(output_limit(Some(1 << 40), &target, None), UNKNOWN_CONTEXT);
    // thinking: the request's level, else the model's api-config, else its feature's
    let configured = local_target(Some(json!({"enable_thinking": true})), None);
    assert!(thinking(Some(ReasoningLevel::High), None, &target));
    assert!(!thinking(Some(ReasoningLevel::Low), None, &configured));
    assert!(thinking(None, None, &configured));
    assert!(thinking(None, Some(ReasoningLevel::Medium), &target));
    assert!(!thinking(None, None, &target));
}

fn ask_of(choice: Choice, parallel: bool) -> Ask {
    Ask {
        tools: vec![search_tool()],
        choice,
        parallel,
        max_tokens: 10,
        ..Ask::default()
    }
}

/// The cache's namespace: the caller's own (the same for every conversation of one client), another for another
/// `prompt_cache_key` or `user`; the chat script tells conversations apart within it by their messages. A
/// `prompt_cache_key` out of bounds is refused.
#[test]
fn the_cache_namespace_is_the_callers() {
    let turn = |messages: Json, extra: Json| {
        let mut body = json!({"model": "x", "messages": messages});
        if let (Json::Object(body), Json::Object(extra)) = (&mut body, extra) {
            body.extend(extra);
        }
        let prepared = prepare(Kind::Chat, body.to_string().as_bytes()).unwrap();
        read_chat(&prepared.fields, prepared.prompt_chars)
            .unwrap()
            .conversation()
    };
    let first = json!([{"role": "system", "content": "be brief"}, {"role": "user", "content": "hello"}]);
    let other = json!([{"role": "system", "content": "be brief"}, {"role": "user", "content": "goodbye"}]);
    let key = turn(first.clone(), json!({}));
    assert_eq!(key.len(), 32);
    assert_eq!(key, turn(other.clone(), json!({})), "one namespace for the caller's conversations");
    assert_ne!(key, turn(first.clone(), json!({"user": "end-user-2"})), "another end user");
    let keyed = turn(first, json!({"prompt_cache_key": "c-1"}));
    assert_ne!(keyed, key);
    assert_eq!(keyed, turn(other.clone(), json!({"prompt_cache_key": "c-1"})), "the caller's key decides");
    assert_ne!(keyed, turn(other, json!({"prompt_cache_key": "c-2"})));
    for bad in [
        json!(""),
        json!("a\nb"),
        json!("x".repeat(MAX_CACHE_KEY_CHARS + 1)),
        json!(5),
    ] {
        let refused = chat_refused(json!({"model": "x", "messages": [{"role": "user", "content": "hi"}],
            "prompt_cache_key": bad}));
        assert_eq!(refused["error"]["param"], "prompt_cache_key", "{refused}");
    }
}

/// A schema the grammar cannot hold (an object of more than 64 required properties), as a response format or a tool's
/// parameters, is the caller's 400, not the engine's failure.
#[test]
fn a_schema_the_grammar_cannot_hold_is_refused() {
    let names: Vec<String> = (0..=MAX_REQUIRED).map(|at| format!("p{at}")).collect();
    let properties: Map<String, Json> = names
        .iter()
        .map(|name| (name.clone(), json!({"type": "string"})))
        .collect();
    let wide = json!({"type": "object", "properties": {"inner": {"type": "object", "properties": properties,
        "required": names}}});
    let user = json!([{"role": "user", "content": "hi"}]);
    let schema = chat_refused(json!({"model": "x", "messages": user,
        "response_format": {"type": "json_schema", "json_schema": {"name": "r", "schema": wide}}}));
    assert_eq!(
        (schema["error"]["type"].as_str(), schema["error"]["param"].as_str()),
        (Some("invalid_request_error"), Some("response_format")),
        "{schema}"
    );
    assert!(schema["error"]["message"]
        .as_str()
        .unwrap_or_default()
        .contains("65 required"));
    let tool = chat_refused(json!({"model": "x", "messages": user,
        "tools": [{"type": "function", "function": {"name": "wide", "parameters": wide}}]}));
    assert_eq!(tool["error"]["param"], "tools", "{tool}");
    // 64 are held
    let mut held = wide.clone();
    held["properties"]["inner"]["required"] = json!(names[..MAX_REQUIRED]);
    let prepared = prepare(
        Kind::Chat,
        json!({"model": "x", "messages": user, "response_format":
            {"type": "json_schema", "json_schema": {"name": "r", "schema": held}}})
        .to_string()
        .as_bytes(),
    )
    .unwrap();
    assert!(read_chat(&prepared.fields, prepared.prompt_chars).is_ok());
}

/// A required call's JSON reply is read as the call, and without parallel calls only the first call is passed on.
#[test]
fn the_shaper_reads_a_required_call_and_one_call_without_parallel() {
    let mut shaper = Shaper::new(&ask_of(Choice::Required, true));
    let mut out = Vec::new();
    for delta in ["{\"name\": \"find_", "orders\", \"arguments\": {\"status\": \"open\"}}"] {
        shaper.push(
            ProviderEvent::Text {
                index: 0,
                delta: delta.to_string(),
            },
            &mut out,
        );
    }
    shaper.push(ProviderEvent::Finish(Finish::Stop), &mut out);
    assert!(out.is_empty(), "held to the end: {out:?}");
    shaper.end(&mut out);
    assert!(
        matches!(&out[0], Out::Call { index: 0, name, .. } if name == "find_orders"),
        "{out:?}"
    );
    assert_eq!(
        out[1],
        Out::Args {
            index: 0,
            delta: "{\"status\":\"open\"}".to_string()
        }
    );
    assert_eq!(shaper.finish, Some(Finish::ToolCalls));

    let mut shaper = Shaper::new(&ask_of(Choice::Auto, false));
    let mut out = Vec::new();
    for index in 0..2 {
        shaper.push(
            ProviderEvent::ToolStart {
                index,
                call_id: format!("c{index}"),
                name: "find_orders".to_string(),
            },
            &mut out,
        );
        shaper.push(
            ProviderEvent::ToolArgs {
                index,
                delta: "{}".to_string(),
            },
            &mut out,
        );
        shaper.push(ProviderEvent::ToolEnd { index }, &mut out);
    }
    shaper.push(ProviderEvent::Finish(Finish::ToolCalls), &mut out);
    shaper.end(&mut out);
    assert_eq!(out.len(), 2, "{out:?}");
    assert_eq!(shaper.finish, Some(Finish::ToolCalls));
}

/// The SSE frames of a stream (`data:` lines), `[DONE]` as a string.
fn frames(text: &str) -> Vec<(Option<String>, Json)> {
    let mut out = Vec::new();
    for block in text.split("\n\n").filter(|block| !block.trim().is_empty()) {
        let mut event = None;
        let mut data = String::new();
        for line in block.lines() {
            if let Some(name) = line.strip_prefix("event: ") {
                event = Some(name.to_string());
            } else if let Some(rest) = line.strip_prefix("data: ") {
                data.push_str(rest);
            }
        }
        let json = serde_json::from_str(&data).unwrap_or(Json::String(data));
        out.push((event, json));
    }
    out
}

/// A [`Respond`] that keeps what a call's work answers.
#[derive(Default)]
struct Kept {
    reply: Option<Reply>,
    content_type: Option<String>,
    bytes: Vec<u8>,
    gone: CancelToken,
}

impl Respond for Kept {
    fn reply(&mut self, reply: Reply) {
        self.reply = Some(reply);
    }
    fn start(&mut self) -> bool {
        self.start_bytes("text/event-stream")
    }
    fn send(&mut self, text: &str, deadline: Instant) -> bool {
        self.send_bytes(text.as_bytes(), deadline)
    }
    fn start_bytes(&mut self, content_type: &str) -> bool {
        self.content_type = Some(content_type.to_string());
        true
    }
    fn send_bytes(&mut self, bytes: &[u8], _deadline: Instant) -> bool {
        self.bytes.extend_from_slice(bytes);
        true
    }
    fn fail_bytes(&mut self) {}
    fn gone(&self) -> CancelToken {
        self.gone.clone()
    }
}

impl Kept {
    fn json(&self) -> (u16, Json) {
        let reply = self.reply.as_ref().expect("a reply");
        (reply.status, serde_json::from_str(&reply.body).unwrap_or(Json::Null))
    }

    fn frames(&self) -> Vec<(Option<String>, Json)> {
        assert!(self.reply.is_none(), "{:?}", self.reply);
        frames(&String::from_utf8_lossy(&self.bytes))
    }
}

/// Chat on the built-in engine end to end through [`serve`], on a test database and the fake engine's chat
/// (`fake:chat`): whole and streamed Chat Completions (content, reasoning, a tool call and its arguments' deltas, two
/// calls and one without `parallel_tool_calls`, a required call, a response schema, stop strings, the limit, the usage
/// chunk), the key/value cache kept per conversation, whole and streamed Responses, a stream that fails midway, `/models`
/// with the context, each call one `LlmCall` of source `gateway`; and the refusals in OpenAI's shape (logged with their
/// status, a context overflow with no usage): an unknown alias, a model that is not a chat model, an image, a model the
/// engine cannot run, a prompt over the context, `require-client` and the quota.
#[test]
fn chat_on_the_built_in_engine_answers_through_the_gateway() {
    moqui_core::script::clear_context_stack();
    let context = moqui_core::context::ExecutionContextFactory::test_context_with_conf(
        r#"<moqui-conf><llm-facade enabled="true">
    <content-log enabled="true"/>
    <endpoint id="local" protocol="local" local="true"/>
    <model id="here-chat" endpoint="local" name="fake:chat"><api-config>{"think": true, "context": 2048}</api-config></model>
    <model id="tight-chat" endpoint="local" name="fake:chat"><api-config>{"context": 40}</api-config></model>
    <model id="flaky-chat" endpoint="local" name="fake:chat"><api-config>{"fail_after": 6}</api-config></model>
    <model id="here-embed" endpoint="local" name="fake:embed"/>
    <model id="gone-chat" endpoint="local" name="qwen-not-here"/>
    <gateway enabled="true" require-client="true">
        <alias name="chat" model="here-chat"/><alias name="tight" model="tight-chat"/><alias name="flaky" model="flaky-chat"/>
        <alias name="embed" model="here-embed"/><alias name="gone" model="gone-chat"/>
    </gateway>
</llm-facade></moqui-conf>"#,
    );
    let facade = moqui_core::testing::open();
    context.factory().set_entity(facade.clone());
    let _entered = context.enter();
    for (entity, fields) in [
        (
            "moqui.security.UserAccount",
            &[("userId", "GL_ANN"), ("username", "ann.local")][..],
        ),
        (
            "moqui.security.UserAccount",
            &[("userId", "GL_BOB"), ("username", "bob.local")][..],
        ),
        (
            "moqui.security.UserAccount",
            &[("userId", "GL_CAL"), ("username", "cal.local")][..],
        ),
        ("moqui.security.UserGroup", &[("userGroupId", "GL_USERS")][..]),
        (
            "moqui.security.UserGroupMember",
            &[("userGroupId", "GL_USERS"), ("userId", "GL_ANN")][..],
        ),
        (
            "moqui.security.UserGroupMember",
            &[("userGroupId", "GL_USERS"), ("userId", "GL_BOB")][..],
        ),
        (
            "moqui.security.UserGroupMember",
            &[("userGroupId", "GL_USERS"), ("userId", "GL_CAL")][..],
        ),
        (
            "moqui.security.UserGroupPermission",
            &[("userGroupId", "GL_USERS"), ("userPermissionId", "LlmGatewayUse")][..],
        ),
        (
            "moqui.llm.LlmQuota",
            &[
                ("quotaId", "GL_CAL_TOKENS"),
                ("userId", "GL_CAL"),
                ("scope", "gateway"),
                ("maxTokens", "5"),
            ][..],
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
    // a key for the gateway alone is its own client; an account's key needs an LlmApiClient with require-client
    let key_of = |username: &str, scoped: bool| {
        moqui_core::user::internal_login_user(username).unwrap();
        let key = if scoped {
            moqui_core::user::get_scoped_key("gateway", "a client").unwrap()
        } else {
            moqui_core::user::get_login_key(None).unwrap()
        };
        moqui_core::user::logout().unwrap();
        key
    };
    let (ann, bob, cal) = (
        key_of("ann.local", true),
        key_of("bob.local", false),
        key_of("cal.local", true),
    );
    let factory = Arc::clone(context.factory());
    let send = |key: &str, method: &str, path: &str, body: Option<Json>| -> Kept {
        let request = HttpRequest {
            method: method.to_string(),
            path: path.to_string(),
            headers: vec![
                ("authorization".to_string(), format!("Bearer {key}")),
                ("content-type".to_string(), "application/json".to_string()),
            ],
            body: body.map(|body| body.to_string().into_bytes()).unwrap_or_default(),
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
    let chat = |key: &str, body: Json| send(key, "POST", "/chat/completions", Some(body));
    let calls = || -> Vec<moqui_core::entity::EntityValue> {
        let _authz = ExecutionContext::with_current(ExecutionContext::disable_authz);
        facade
            .find("moqui.llm.LlmCall")
            .unwrap()
            .eq("userId", Value::string("GL_ANN"))
            .order_by("startDate", false)
            .order_by("callId", false)
            .list()
            .unwrap()
            .values()
            .to_vec()
    };
    let text = |row: &moqui_core::entity::EntityValue, field: &str| {
        row.get(field)
            .map(moqui_lib::object::to_plain_string)
            .unwrap_or_default()
    };
    let hello = json!([{"role": "system", "content": "be brief"}, {"role": "user", "content": "hello"}]);

    // /models: the chat model with its context, the others without
    let (status, models) = send(&ann, "GET", "/models", None).json();
    assert_eq!(status, 200, "{models}");
    let model = |id: &str| {
        models["data"]
            .as_array()
            .unwrap()
            .iter()
            .find(|model| model["id"] == id)
            .cloned()
            .unwrap_or(Json::Null)
    };
    assert_eq!(model("chat")["context_length"], 2048, "{models}");
    assert!(model("embed").get("context_length").is_none(), "{models}");

    // whole: the reply, its finish and usage, logged as a gateway call with what the engine was sent
    let (status, body) = chat(&ann, json!({"model": "chat", "messages": hello, "max_tokens": 100_000})).json();
    assert_eq!(status, 200, "{body}");
    assert_eq!(
        (body["object"].as_str(), body["model"].as_str()),
        (Some("chat.completion"), Some("fake:chat"))
    );
    let choice = &body["choices"][0];
    assert_eq!(choice["message"]["content"], "Fake local reply to: hello", "{body}");
    assert_eq!(choice["finish_reason"], "stop");
    assert!(choice["message"].get("reasoning_content").is_none());
    assert!(body["usage"]["prompt_tokens"].as_u64().unwrap() > 0, "{body}");
    let logged = calls();
    let row = logged.last().unwrap();
    assert_eq!(
        (
            text(row, "source").as_str(),
            text(row, "endpointId").as_str(),
            text(row, "finishReason").as_str(),
            text(row, "usageEstimated") == "Y"
        ),
        ("gateway", "local", "stop", false)
    );
    let sent: Json = serde_json::from_str(&text(row, "requestJson")).unwrap();
    assert_eq!(sent["options"]["neutral_assistant"], true, "{sent}");
    assert_eq!(
        sent["options"]["max_tokens"], 2048,
        "the context bounds the limit: {sent}"
    );

    // reasoning, asked for: reasoning_content and its tokens
    let (_, body) = chat(
        &ann,
        json!({"model": "chat", "messages": hello, "reasoning_effort": "high"}),
    )
    .json();
    let message = &body["choices"][0]["message"];
    assert_eq!(
        (
            message["reasoning_content"].as_str().map(str::trim),
            message["content"].as_str()
        ),
        (Some("Fake thinking about: hello"), Some("Fake local reply to: hello")),
        "{body}"
    );
    assert!(
        body["usage"]["completion_tokens_details"]["reasoning_tokens"]
            .as_u64()
            .unwrap()
            > 0
    );

    // streamed: the role first, the content in pieces, the finish, the usage chunk asked for, [DONE]
    let kept = chat(
        &ann,
        json!({"model": "chat", "messages": hello, "stream": true, "stream_options": {"include_usage": true}}),
    );
    assert_eq!(kept.content_type.as_deref(), Some("text/event-stream"));
    let frames = kept.frames();
    assert_eq!(frames[0].1["choices"][0]["delta"]["role"], "assistant");
    assert_eq!(frames[0].1["object"], "chat.completion.chunk");
    let content: String = frames
        .iter()
        .filter_map(|(_, chunk)| chunk["choices"][0]["delta"]["content"].as_str())
        .collect();
    assert_eq!(content, "Fake local reply to: hello");
    assert!(frames.len() > 5, "in pieces: {}", frames.len());
    let at = frames.len();
    assert_eq!(frames[at - 3].1["choices"][0]["finish_reason"], "stop");
    assert_eq!(frames[at - 2].1["choices"], json!([]));
    assert!(frames[at - 2].1["usage"]["total_tokens"].as_u64().unwrap() > 0);
    assert_eq!(frames[at - 1].1, json!("[DONE]"));
    assert!(
        frames[..at - 2]
            .iter()
            .all(|(_, chunk)| chunk.get("usage") == Some(&Json::Null)),
        "the other chunks carry a null usage, as OpenAI's: {frames:?}"
    );
    let kept = chat(&ann, json!({"model": "chat", "messages": hello, "stream": true}));
    assert!(kept.frames().iter().all(|(_, chunk)| chunk.get("usage").is_none()));

    // the key/value cache is kept per conversation: another conversation of the same client (a proxy's other end user)
    // gets no cached tokens from this one, while this one's next turn does
    let cached = |messages: Json| {
        let (status, body) = chat(&ann, json!({"model": "chat", "messages": messages})).json();
        assert_eq!(status, 200, "{body}");
        body["usage"]["prompt_tokens_details"]["cached_tokens"]
            .as_u64()
            .unwrap()
    };
    let system = json!({"role": "system", "content": "You answer questions about the orders of this shop."});
    let first = json!([system, {"role": "user", "content": "Where is order 1?"}]);
    assert_eq!(cached(first.clone()), 0);
    assert_eq!(
        cached(json!([system, {"role": "user", "content": "What did I buy?"}])),
        0,
        "another conversation"
    );
    let mut next = first.as_array().unwrap().clone();
    next.push(json!({"role": "assistant", "content": "Fake local reply to: Where is order 1?"}));
    next.push(json!({"role": "user", "content": "And order 2?"}));
    let following = cached(Json::Array(next.clone()));
    assert!(following > 0, "the conversation's next turn");
    // another conversation that starts as this one did and guesses what came next (a reply, a question) learns
    // nothing of it: none of this conversation's cache is reused unless all of its messages are sent
    let mut guess = first.as_array().unwrap().clone();
    guess.push(json!({"role": "assistant", "content": "Fake local reply to: Where"}));
    guess.push(json!({"role": "user", "content": "And order 3?"}));
    assert_eq!(cached(Json::Array(guess)), 0, "a guess at another conversation's reply");
    next.push(json!({"role": "assistant", "content": "Fake local reply to: And order 2?"}));
    next.push(json!({"role": "user", "content": "And order 3?"}));
    assert!(cached(Json::Array(next)) > following, "the conversation's turn after, its own cache still kept");

    // a tool call, whole and streamed (its arguments in deltas of the call's index)
    let ask_tool = json!({"model": "chat", "tools": [search_tool()],
        "messages": [{"role": "user", "content": "please find_orders"}]});
    let (_, body) = chat(&ann, ask_tool.clone()).json();
    let choice = &body["choices"][0];
    assert_eq!(choice["finish_reason"], "tool_calls", "{body}");
    assert!(choice["message"]["content"].is_null());
    let call = &choice["message"]["tool_calls"][0];
    assert_eq!(call["function"]["name"], "find_orders");
    let arguments: Json = serde_json::from_str(call["function"]["arguments"].as_str().unwrap()).unwrap();
    assert_eq!(arguments, json!({"status": "text"}));
    let mut streamed = ask_tool.clone();
    streamed["stream"] = json!(true);
    let frames = chat(&ann, streamed).frames();
    let calls_of: Vec<&Json> = frames
        .iter()
        .filter_map(|(_, chunk)| chunk["choices"][0]["delta"]["tool_calls"].get(0))
        .collect();
    assert_eq!(calls_of[0]["function"]["name"], "find_orders");
    assert!(calls_of[0]["id"].as_str().is_some_and(|id| !id.is_empty()));
    let arguments: String = calls_of
        .iter()
        .filter(|call| call["index"] == 0)
        .filter_map(|call| call["function"]["arguments"].as_str())
        .collect();
    assert_eq!(
        serde_json::from_str::<Json>(&arguments).unwrap(),
        json!({"status": "text"})
    );
    assert!(frames
        .iter()
        .any(|(_, chunk)| chunk["choices"][0]["finish_reason"] == "tool_calls"));

    // two calls in one reply, and only the first without parallel_tool_calls (whole and streamed)
    let people = json!({"type": "function", "function": {"name": "find_people", "parameters": {"type": "object"}}});
    let two = json!({"model": "chat", "tools": [search_tool(), people],
        "messages": [{"role": "user", "content": "please find_orders and find_people"}]});
    let names = |body: &Json| -> Vec<String> {
        body["choices"][0]["message"]["tool_calls"]
            .as_array()
            .into_iter()
            .flatten()
            .filter_map(|call| call["function"]["name"].as_str().map(str::to_string))
            .collect()
    };
    let (_, body) = chat(&ann, two.clone()).json();
    assert_eq!(names(&body), ["find_orders", "find_people"], "{body}");
    let mut one = two.clone();
    one["parallel_tool_calls"] = json!(false);
    let (_, body) = chat(&ann, one.clone()).json();
    assert_eq!(names(&body), ["find_orders"], "{body}");
    assert_eq!(body["choices"][0]["finish_reason"], "tool_calls");
    one["stream"] = json!(true);
    let streamed: Vec<Json> = chat(&ann, one)
        .frames()
        .iter()
        .filter_map(|(_, chunk)| chunk["choices"][0]["delta"]["tool_calls"].get(0).cloned())
        .collect();
    assert!(
        !streamed.is_empty() && streamed.iter().all(|call| call["index"] == 0),
        "{streamed:?}"
    );
    assert!(streamed.iter().all(|call| call["function"]["name"] != "find_people"));

    // a required call though the message names no tool, and a response schema
    let (_, body) = chat(
        &ann,
        json!({"model": "chat", "messages": hello, "tools": [search_tool()], "tool_choice": "required"}),
    )
    .json();
    assert_eq!(
        body["choices"][0]["message"]["tool_calls"][0]["function"]["name"], "find_orders",
        "{body}"
    );
    let (_, body) = chat(
        &ann,
        json!({"model": "chat", "messages": hello, "response_format": {"type": "json_schema", "json_schema":
            {"name": "t", "schema": {"type": "object", "properties": {"title": {"type": "string"}}}}}}),
    )
    .json();
    let content: Json = serde_json::from_str(body["choices"][0]["message"]["content"].as_str().unwrap()).unwrap();
    assert_eq!(content, json!({"title": "text"}));

    // stop strings end the reply; the limit cuts it (finish length)
    let (_, body) = chat(&ann, json!({"model": "chat", "messages": hello, "stop": ["reply"]})).json();
    assert_eq!(body["choices"][0]["message"]["content"], "Fake local", "{body}");
    let (_, body) = chat(&ann, json!({"model": "chat", "messages": hello, "max_tokens": 2})).json();
    assert_eq!(
        (
            body["choices"][0]["message"]["content"].as_str(),
            body["choices"][0]["finish_reason"].as_str()
        ),
        (Some("Fake loc"), Some("length")),
        "{body}"
    );

    // Responses, whole and streamed with a tool call
    let (status, body) = send(
        &ann,
        "POST",
        "/responses",
        Some(json!({"model": "chat", "instructions": "be brief", "input": "hello"})),
    )
    .json();
    assert_eq!(status, 200, "{body}");
    assert_eq!(
        (body["object"].as_str(), body["status"].as_str()),
        (Some("response"), Some("completed"))
    );
    assert_eq!(
        body["output"][0]["content"][0]["text"], "Fake local reply to: hello",
        "{body}"
    );
    assert!(body["usage"]["input_tokens"].as_u64().unwrap() > 0);
    let kept = send(
        &ann,
        "POST",
        "/responses",
        Some(json!({"model": "chat", "stream": true, "input": "please find_orders",
            "tools": [{"type": "function", "name": "find_orders",
                "parameters": {"type": "object", "properties": {"status": {"type": "string"}}}}]})),
    );
    let frames = kept.frames();
    let kinds: Vec<&str> = frames.iter().filter_map(|(event, _)| event.as_deref()).collect();
    assert_eq!(kinds.first(), Some(&"response.created"), "{kinds:?}");
    assert_eq!(kinds.last(), Some(&"response.completed"), "{kinds:?}");
    assert!(kinds.contains(&"response.function_call_arguments.delta"), "{kinds:?}");
    let done = &frames.last().unwrap().1["response"];
    assert_eq!(done["output"][0]["type"], "function_call", "{done}");
    assert_eq!(done["output"][0]["name"], "find_orders");
    let sequence: Vec<u64> = frames
        .iter()
        .filter_map(|(_, event)| event["sequence_number"].as_u64())
        .collect();
    assert!(sequence.windows(2).all(|pair| pair[1] == pair[0] + 1), "{sequence:?}");

    // a stream that fails midway: Responses' `error` event (its type, code and sequence number) and `response.failed`;
    // Chat Completions' error frame, no [DONE]; logged as the error it was
    let kept = send(
        &ann,
        "POST",
        "/responses",
        Some(json!({"model": "flaky", "stream": true, "input": "hello"})),
    );
    let frames = kept.frames();
    let kinds: Vec<&str> = frames.iter().filter_map(|(event, _)| event.as_deref()).collect();
    assert!(kinds.contains(&"response.output_text.delta"), "{kinds:?}");
    assert_eq!(kinds[kinds.len() - 2..], ["error", "response.failed"], "{kinds:?}");
    let (error, failed) = (&frames[frames.len() - 2].1, &frames[frames.len() - 1].1);
    assert_eq!(error["type"], "error", "{error}");
    assert!(error["code"].as_str().is_some_and(|code| !code.is_empty()), "{error}");
    assert!(error["message"].is_string() && error.get("param").is_some(), "{error}");
    assert_eq!(
        error["sequence_number"].as_u64(),
        failed["sequence_number"].as_u64().map(|at| at - 1)
    );
    assert_eq!(failed["response"]["status"], "failed", "{failed}");
    assert_eq!(failed["response"]["error"]["code"], error["code"]);
    let row = calls().last().cloned().unwrap();
    assert_eq!(
        (text(&row, "finishReason").as_str(), text(&row, "errorClass").is_empty()),
        ("error", false)
    );
    let frames = chat(&ann, json!({"model": "flaky", "messages": hello, "stream": true})).frames();
    let last = &frames.last().unwrap().1;
    assert!(last["error"]["code"].is_string(), "{frames:?}");
    assert!(frames.iter().all(|(_, chunk)| *chunk != json!("[DONE]")));

    // the refusals, each in OpenAI's error shape
    let shape = |body: &Json| {
        let error = body["error"].as_object().expect("an error");
        ["message", "type", "param", "code"]
            .iter()
            .all(|key| error.contains_key(*key))
    };
    let (status, body) = chat(&ann, json!({"model": "nope", "messages": hello})).json();
    assert!(
        status == 404 && body["error"]["code"] == "model_not_found" && shape(&body),
        "{body}"
    );
    let (status, body) = chat(&ann, json!({"model": "embed", "messages": hello})).json();
    assert!(
        status == 400 && body["error"]["code"] == "unsupported_model" && shape(&body),
        "{body}"
    );
    let image =
        json!([{"role": "user", "content": [{"type": "image_url", "image_url": {"url": "data:image/png;base64,AA"}}]}]);
    let (status, body) = chat(&ann, json!({"model": "chat", "messages": image})).json();
    assert!(
        status == 400 && body["error"]["code"] == "unsupported_content",
        "{body}"
    );
    let (status, body) = chat(&ann, json!({"model": "gone", "messages": hello, "stream": true})).json();
    assert!(
        status == 503 && body["error"]["code"] == "model_not_available" && shape(&body),
        "{body}"
    );
    assert_eq!(text(calls().last().unwrap(), "httpStatus"), "503");
    let long = json!([{"role": "user", "content": "a long question ".repeat(20)}]);
    let (status, body) = chat(&ann, json!({"model": "tight", "messages": long, "stream": true})).json();
    assert!(
        status == 400 && body["error"]["code"] == "context_length_exceeded",
        "{body}"
    );
    // logged as the refusal it was, with no usage (nothing ran), so no quota counts it
    let row = calls().last().cloned().unwrap();
    assert_eq!(
        (
            text(&row, "finishReason").as_str(),
            text(&row, "httpStatus").as_str(),
            text(&row, "errorClass").is_empty()
        ),
        ("context_overflow", "400", false)
    );
    for field in ["inputTokens", "outputTokens"] {
        assert!(
            ["", "0"].contains(&text(&row, field).as_str()),
            "{field}: {}",
            text(&row, field)
        );
    }
    assert_ne!(text(&row, "usageEstimated"), "Y");
    let (status, body) = chat(&bob, json!({"model": "chat", "messages": hello})).json();
    assert!(
        status == 403 && body["error"]["code"] == "client_required" && shape(&body),
        "{body}"
    );
    let (status, body) = chat(&cal, json!({"model": "chat", "messages": hello})).json();
    assert!(
        status == 429 && body["error"]["code"] == "insufficient_quota" && shape(&body),
        "{body}"
    );
}
