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

use serde_json::{json, Map, Value as Json};

use super::*;
use crate::request::{prepare, Effort, Kind};
use crate::ApiError;

fn refusal(error: ApiError) -> (u16, Json) {
    (error.status, error.json())
}

fn chat_refused(body: Json) -> Json {
    let prepared = prepare(Kind::Chat, body.to_string().as_bytes()).unwrap();
    refusal(read_chat(&prepared.fields).unwrap_err()).1
}

fn search_tool() -> Json {
    json!({"type": "function", "function": {"name": "find_orders", "description": "Finds orders",
        "parameters": {"type": "object", "properties": {"status": {"type": "string"}}}}})
}

#[test]
fn glimmer_keeps_reasoning_before_parallel_calls_and_associates_each_result_by_id() {
    let request = json!({"model":"alias","messages":[
        {"role":"user","content":"Check."},
        {"role":"assistant","reasoning_content":"plan","content":"Checking","tool_calls":[
            {"id":"a","type":"function","function":{"name":"find","arguments":"{\"code\":\"021\"}"}},
            {"id":"b","type":"function","function":{"name":"total","arguments":"{}"}}
        ]},
        {"role":"tool","tool_call_id":"b","content":"2"},
        {"role":"tool","tool_call_id":"a","content":"found"}
    ]});
    let ask = read_chat(request.as_object().unwrap()).unwrap();
    let local = body(&ask, "muse-glimmer-1.5-30b-int4", "user", "key");
    let messages = &local["messages"];
    assert_eq!(messages[1]["reasoning_content"], "plan");
    assert_eq!(messages[1]["content"], "Checking");
    assert_eq!(messages[1]["tool_calls"][0]["function"]["arguments"]["code"], "021");
    assert_eq!(messages[2]["name"], "total");
    assert_eq!(messages[3]["name"], "find");
    assert_eq!(local["options"]["neutral_assistant"], true);
    assert_eq!(
        body(&ask, "nemochonk-nano-95b-a7b-preview-mxfp4_moe", "user", "key")["messages"],
        *messages
    );
    assert!(body(&ask, "other", "user", "key")["messages"][1]["reasoning_content"].is_null());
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
    let ask = read_chat(&prepared.fields).unwrap();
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
    let sound =
        |sound: Json| user(json!([{"type": "text", "text": "Hear:"}, {"type": "input_audio", "input_audio": sound}]));
    let heard = read_chat(sound(json!({"data": "UklG", "format": "wav"})).as_object().unwrap()).unwrap();
    assert_eq!((heard.images, heard.sounds), (vec![b"RIF".to_vec()], 1));
    let parts = json!([{"type": "text", "text": "Hear:"}, {"type": "audio", "audio": 0}]);
    assert_eq!(heard.messages[0]["content"], parts);
    // its file is no text of the prompt
    let long = "UklG".repeat(MAX_PROMPT_CHARS / 4 + 1);
    assert!(read_chat(sound(json!({"data": long, "format": "wav"})).as_object().unwrap()).is_ok());
    for (given, code) in [
        (json!({"data": "UklG", "format": "mp3"}), "unsupported_audio"),
        (json!({"format": "wav"}), "invalid_value"),
        (json!({"data": "?", "format": "wav"}), "invalid_audio"),
    ] {
        assert_eq!(chat_refused(sound(given))["error"]["code"], code);
    }
    let file = user(json!([{"type": "file", "file": {"file_id": "f"}}]));
    assert_eq!(chat_refused(file)["error"]["code"], "unsupported_content");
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
    let ask = read_responses(&prepared.fields).unwrap();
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
    let (status, error) = refusal(read_responses(&prepared.fields).unwrap_err());
    assert_eq!((status, error["error"]["param"].as_str()), (400, Some("input")));
}

/// The body the engine is sent: a required call's schema (one tool's, or any of them) with the call told in the system
/// message and no tools for the template, no tools for `none` or beside a response schema, the limit and thinking, the
/// conversation's cache and the assistant's text made ordinary; the limit's rule.
#[test]
fn the_body_holds_a_required_call_and_the_options() {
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
    let body = body(&ask, "fake:chat", "ANN", "gateway:C1");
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
    let required = super::body(&ask, "fake:chat", "ANN", "g");
    assert!(required["options"]["schema"]["anyOf"].is_array());
    let system = required["messages"][0]["content"].as_str().unwrap_or_default();
    assert!(
        system.starts_with("be brief\n\nAnswer only with a call") && system.contains("find_orders"),
        "the note joins the system message: {system}"
    );
    assert_eq!(required["messages"].as_array().map(Vec::len), Some(2));
    ask.choice = Choice::None;
    let none = super::body(&ask, "fake:chat", "ANN", "g");
    assert!(none["options"].get("tools").is_none());
    assert_eq!(none["options"]["schema"], json!({"type": "string"}));
    assert_eq!(none["messages"][0]["content"], "be brief");
    // auto beside a response schema: the reply is held to the schema, so no tool is offered; without one they are
    ask.choice = Choice::Auto;
    assert!(super::body(&ask, "fake:chat", "ANN", "g")["options"]
        .get("tools")
        .is_none());
    ask.schema = None;
    assert_eq!(
        super::body(&ask, "fake:chat", "ANN", "g")["options"]["tools"],
        json!([search_tool()])
    );

    // the limit: the request's, at most the model's own and its context; else the model's, else the default
    assert_eq!(output_limit(Some(5000), Some(2000), Some(1000)), 1000);
    assert_eq!(output_limit(Some(500), Some(2000), None), 500);
    assert_eq!(output_limit(None, Some(2000), None), 2000);
    assert_eq!(output_limit(None, None, None), DEFAULT_OUTPUT);
    assert_eq!(output_limit(Some(1 << 40), None, None), UNKNOWN_CONTEXT);
}

/// The request's effort on a model with levels of its own (Qwen4's `reasoning_effort`): the level's options go to the
/// script, under the body's own fields (the sampling, `max_tokens`, `enable_thinking`, the cache's) and without `tools`
/// or `schema`, and it thinks as they say; with no levels, or none for the effort, it thinks at medium or more; no
/// effort asked is neither.
#[test]
fn the_effort_gives_the_models_options_for_its_level() {
    let levels = json!({"none": {"reasoning_effort": "off"}, "medium": {"reasoning_effort": "low"},
        "high": {"reasoning_effort": "high", "temperature": 0.5, "max_tokens": 9, "cache": "theirs",
            "tools": [{"type": "function"}], "schema": {"type": "string"}}});
    let levels = levels.as_object();
    let mut ask = Ask {
        messages: vec![json!({"role": "user", "content": "hi"})],
        max_tokens: 100,
        ..Ask::default()
    };
    ask.sampling.insert("temperature".to_string(), json!(0.2));
    let options = |ask: &Ask| body(ask, "m", "ANN", "c")["options"].clone();

    ask.reason(Some(Effort::High), levels);
    let high = options(&ask);
    assert_eq!(
        (
            &high["reasoning_effort"],
            &high["enable_thinking"],
            &high["temperature"],
            &high["max_tokens"]
        ),
        (&json!("high"), &json!(true), &json!(0.2), &json!(100)),
        "{high}"
    );
    // the body's own fields over the level's: the cache's namespace; a level gives no tools or schema
    assert_eq!(high["cache"], "ANN\nc");
    assert!(high.get("tools").is_none() && high.get("schema").is_none(), "{high}");
    // medium is the model's low effort, which still thinks; none is off
    ask.reason(Some(Effort::Medium), levels);
    assert_eq!(
        (&options(&ask)["reasoning_effort"], ask.thinking),
        (&json!("low"), true)
    );
    ask.reason(Some(Effort::Off), levels);
    assert_eq!(
        (&options(&ask)["reasoning_effort"], ask.thinking),
        (&json!("off"), false)
    );
    // a level the model has no options for, and a model with none: thinking at medium or more
    ask.reason(Some(Effort::Low), levels);
    assert!(options(&ask).get("reasoning_effort").is_none() && !ask.thinking);
    ask.reason(Some(Effort::Max), None);
    assert!(options(&ask).get("reasoning_effort").is_none() && ask.thinking);
    ask.reason(None, levels);
    assert!(options(&ask).get("reasoning_effort").is_none() && !ask.thinking);
    assert_eq!(
        [Effort::Off, Effort::Low, Effort::Medium, Effort::High, Effort::Max].map(Effort::level),
        ["none", "low", "medium", "high", "max"]
    );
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
        read_chat(&prepared.fields).unwrap().conversation()
    };
    let first = json!([{"role": "system", "content": "be brief"}, {"role": "user", "content": "hello"}]);
    let other = json!([{"role": "system", "content": "be brief"}, {"role": "user", "content": "goodbye"}]);
    let key = turn(first.clone(), json!({}));
    assert_eq!(key.len(), 32);
    assert_eq!(
        key,
        turn(other.clone(), json!({})),
        "one namespace for the caller's conversations"
    );
    assert_ne!(
        key,
        turn(first.clone(), json!({"user": "end-user-2"})),
        "another end user"
    );
    let keyed = turn(first, json!({"prompt_cache_key": "c-1"}));
    assert_ne!(keyed, key);
    assert_eq!(
        keyed,
        turn(other.clone(), json!({"prompt_cache_key": "c-1"})),
        "the caller's key decides"
    );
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
    assert!(read_chat(&prepared.fields).is_ok());
}

/// The refusal of a prompt over the model's context, in OpenAI's shape.
#[test]
fn a_prompt_over_the_context_is_context_length_exceeded() {
    let (status, body) = refusal(context_error());
    assert_eq!(
        (status, body["error"]["code"].as_str(), body["error"]["param"].as_str()),
        (400, Some("context_length_exceeded"), Some("messages"))
    );
}

/// The prompt's bound is the readers' own: fields read with no `prepare` before them are counted and refused past
/// [`MAX_PROMPT_CHARS`], whatever a caller has counted.
#[test]
fn the_prompt_bound_is_counted_by_the_readers() {
    let long = "x".repeat(MAX_PROMPT_CHARS + 1);
    let chat = json!({"messages": [{"role": "user", "content": long}]});
    let refused = read_chat(chat.as_object().unwrap()).unwrap_err();
    assert_eq!(refused.code.as_deref(), Some("context_length_exceeded"), "{refused}");
    let responses = json!({"instructions": long, "input": "hi"});
    let refused = read_responses(responses.as_object().unwrap()).unwrap_err();
    assert_eq!(refused.code.as_deref(), Some("context_length_exceeded"), "{refused}");
}

/// An image is its bytes in a `data:` URL, in a user's message or a tool's result; nothing is fetched or opened, and no
/// JSON is an image by its shape.
#[test]
fn images_are_read_from_data_urls_alone() {
    let image = |url: &str| json!({"type": "image_url", "image_url": {"url": url}});
    let png = "data:image/png;base64,iVBORw==";
    let chat = |messages: Json| {
        let body = json!({"model": "x", "messages": messages});
        read_chat(&prepare(Kind::Chat, body.to_string().as_bytes()).unwrap().fields)
    };
    let ask = chat(json!([
        {"role": "user", "content": [image(png), {"type": "text", "text": "what"}]},
        {"role": "assistant", "tool_calls": [{"id": "c1", "type": "function", "function": {"name": "look", "arguments": "{}"}}]},
        {"role": "tool", "tool_call_id": "c1", "content": [{"type": "text", "text": "a page"}, image("DATA:image/webp;base64,AAEC")]},
    ]))
    .unwrap();
    assert_eq!(ask.images, [b"\x89PNG".to_vec(), vec![0, 1, 2]]);
    let (first, second) = (
        json!({"type": "image", "image": 0}),
        json!({"type": "image", "image": 1}),
    );
    assert_eq!(
        ask.messages[0]["content"],
        json!([first, {"type": "text", "text": "what"}])
    );
    assert_eq!(
        ask.messages[2]["content"],
        json!([{"type": "text", "text": "a page"}, second])
    );

    let body = json!({"model": "x", "input": [
        {"role": "user", "content": [{"type": "input_image", "image_url": png}]},
        {"type": "function_call", "call_id": "c1", "name": "look", "arguments": "{}"},
        {"type": "function_call_output", "call_id": "c1", "output": [{"type": "input_image", "image_url": png}]}]});
    let ask = read_responses(&prepare(Kind::Responses, body.to_string().as_bytes()).unwrap().fields).unwrap();
    assert_eq!((ask.images.len(), &ask.messages[2]["content"]), (2, &json!([second])));

    let code = |part: Json| {
        let error = chat(json!([{"role": "user", "content": [part]}])).unwrap_err();
        error.json()["error"]["code"].as_str().unwrap().to_string()
    };
    for url in [
        "https://example.com/a.png",
        "http://10.0.0.1/",
        "file:///etc/passwd",
        "/etc/passwd",
        "",
    ] {
        assert_eq!(code(image(url)), "unsupported_image_url", "{url}");
    }
    assert_eq!(code(image("data:image/svg+xml;base64,AAEC")), "unsupported_image");
    assert_eq!(code(image("data:image/png,raw")), "invalid_image_url");
    assert_eq!(code(image("data:image/png;base64,***")), "invalid_image_url");
    assert_eq!(
        code(json!({"type": "input_image", "file_id": "file-1"})),
        "invalid_value"
    );
    // a Responses error names its own field
    let body = json!({"model": "x", "input": [{"role": "user", "content": [image("https://example.com/a.png")]}]});
    let error = read_responses(&prepare(Kind::Responses, body.to_string().as_bytes()).unwrap().fields).unwrap_err();
    assert_eq!(error.param.as_deref(), Some("input"));
    // the engine's own part, sent by a client
    for part in [
        json!({"type": "image", "image": 0}),
        json!({"type": "image", "image": {"tokens": 4}}),
    ] {
        assert_eq!(code(part), "unsupported_content");
    }
    // a system text and an assistant's have none
    for role in ["system", "assistant"] {
        assert!(
            chat(json!([{"role": role, "content": [image(png)]}])).is_err(),
            "{role}"
        );
    }
    // a text part with more to it is its text
    let ask =
        chat(json!([{"role": "user", "content": [{"type": "text", "text": "x", "image": {"tokens": 4}}]}])).unwrap();
    assert_eq!(ask.messages[0]["content"], "x");
}

/// Each tool result is named by its own call, however many calls a conversation has and in whatever order they answer.
#[test]
fn many_tool_results_are_named_by_their_calls() {
    let count = 200;
    let calls: Vec<Json> = (0..count)
        .map(|at| {
            let function = json!({"name": format!("tool_{at}"), "arguments": "{}"});
            json!({"id": format!("c{at}"), "type": "function", "function": function})
        })
        .collect();
    let mut messages = vec![
        json!({"role": "user", "content": "go"}),
        json!({"role": "assistant", "content": null, "tool_calls": calls}),
    ];
    messages.extend(
        (0..count)
            .rev()
            .map(|at| json!({"role": "tool", "tool_call_id": format!("c{at}"), "content": "ok"})),
    );
    let ask = read_chat(json!({"model": "m", "messages": messages}).as_object().unwrap()).unwrap();
    for (at, message) in ask.messages.iter().skip(2).enumerate() {
        assert_eq!(message["name"], json!(format!("tool_{}", count - 1 - at)));
    }
}
