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

//! Chat on the built-in engine: the request a chat script gets (the reading of a model's text into text, reasoning and
//! tool calls is moqui-ml-api's `tool_text`, tested there).

use serde_json::{json, Value as Json};

use super::encode;
use crate::conf::{EndpointConf, ModelConf, ProtocolId, ReasoningLevel};
use crate::provider::{Message, ModelRequest, ResponseSchema, ToolCall, ToolSpec};
use crate::registry::Target;

fn target(api_config: Option<Json>) -> Target {
    let mut model = ModelConf::new("chat", "local", "qwen3-1.7b-q8_0");
    model.api_config = api_config;
    model.max_output = Some(512);
    Target {
        endpoint: EndpointConf::new("local", ProtocolId::Local, ""),
        model,
        reasoning: ReasoningLevel::None,
        feature: None,
        fell_back_from: None,
    }
}

#[test]
fn glimmer_replays_the_current_turns_reasoning_with_its_calls_only_to_the_same_model() {
    use crate::conf::ReasoningReplay;
    use crate::provider::{local::LocalDecoder, sse::SseParser, Assembler, Decoder};
    use moqui_ml_api::script::{CallIds, ScriptText};

    let mut here = target(None);
    here.model.name = "muse-glimmer-1.5-30b-int4".into();
    here.model.behavior.temperature = Some(0.25);
    let options = json!({"tools":[{"type":"function","function":{"name":"find","parameters":{
        "type":"object","properties":{"code":{"type":"string"}}}}}]});
    let mut parser = ScriptText::new(Some("atem"), &options);
    let mut pieces = Vec::new();
    parser.push(" to=self<|message|>pl", &mut pieces);
    parser.push(
        "an<|eom|><|start|>assistant to=commentary<|message|>Checking<|eom|>",
        &mut pieces,
    );
    parser.push(r#"<|start|>assistant to=find<|message|><atem:function_calls><atem:invoke name="find"><atem:parameter name="code">021</atem:parameter></atem:invoke></atem:function_calls>"#, &mut pieces);
    parser.finish(&mut pieces);
    let reply_for = |replay| {
        let mut bytes = super::piece_events(pieces.clone(), &mut CallIds::new(), replay);
        bytes.extend(super::event(&json!({"type":"finish","reason":"tool_calls"})));
        let mut decoder = LocalDecoder::default();
        let mut events = Vec::new();
        for frame in SseParser::new().push(&bytes).unwrap() {
            decoder.frame(&frame, &mut events);
        }
        let mut assembled = Assembler::default();
        for event in events {
            assembled.add(&event);
        }
        assembled.finish(&here)
    };
    assert!(reply_for(false).replay.is_none());
    let reply = reply_for(true);
    assert_eq!(reply.text, "Checking");
    let result = Message::tool_result(&reply.tool_calls[0].id, "find", "result");
    let mut request = ModelRequest {
        history: vec![Message::user("Ask."), reply.assistant_message(), result],
        ..ModelRequest::default()
    };
    let body = encode(&request, &here);
    assert_eq!(body["options"]["temperature"], 0.25);
    let messages = &body["messages"];
    assert_eq!(messages[1]["reasoning_content"], "plan");
    assert_eq!(messages[1]["content"], "Checking");
    assert_eq!(messages[1]["tool_calls"][0]["function"]["arguments"]["code"], "021");
    assert_eq!(messages[1]["tool_calls"][0]["id"], messages[2]["tool_call_id"]);
    assert_eq!(messages[2]["name"], "find");
    // A closing turn offers no tools, but the earlier recovered call still belongs in its history.
    request.history[1].raw = Some("earlier call written as text".to_string());
    let closing = encode(&request, &here);
    assert_eq!(closing["messages"], *messages);
    let mut json_mode = here.clone();
    json_mode.model.behavior.tool_mode = crate::conf::ToolMode::Json;
    let raw = encode(&request, &json_mode);
    assert_eq!(raw["messages"][1]["content"], "earlier call written as text");
    assert!(raw["messages"][1]["tool_calls"].is_null());
    let replayed = |request: &ModelRequest, target: &Target| {
        encode(request, target)["messages"][1]["reasoning_content"].is_string()
    };
    assert!(!replayed(&request, &target(None)));
    let mut other = here.clone();
    other.endpoint.id = "other".to_string();
    assert!(!replayed(&request, &other));
    request.history.push(Message::user("next"));
    assert!(!replayed(&request, &here));
    here.model.behavior.reasoning_replay = ReasoningReplay::All;
    assert!(replayed(&request, &here));
    here.model.behavior.reasoning_replay = ReasoningReplay::None;
    assert!(!replayed(&request, &here));
}

#[test]
fn the_request_is_hugging_faces_messages_tools_and_options() {
    let mut assistant = Message::assistant("Looking.");
    assistant.tool_calls = vec![ToolCall {
        id: "c1".to_string(),
        name: "search".to_string(),
        arguments: json!({"q": "orders"}),
    }];
    let request = ModelRequest {
        system: vec!["You help.".to_string()],
        tools: vec![ToolSpec::new(
            "search",
            "Search.",
            json!({"type": "object", "properties": {"q": {"type": "string"}}}),
        )],
        history: vec![
            Message::user("Find the open orders"),
            assistant,
            Message::tool_result("c1", "search", "3 orders"),
        ],
        response_schema: Some(ResponseSchema {
            name: "out".to_string(),
            schema: json!({"type": "object"}),
            strict: true,
        }),
        cache_key: Some("conversation-9".to_string()),
        ..ModelRequest::default()
    };
    let body = encode(&request, &target(None));
    assert_eq!(
        body["messages"],
        json!([
            {"role": "system", "content": "You help."},
            {"role": "user", "content": "Find the open orders"},
            {"role": "assistant", "content": "Looking.", "neutral_assistant": true, "tool_calls": [
                {"id": "c1", "type": "function", "function": {"name": "search", "arguments": {"q": "orders"}}}]},
            {"role": "tool", "content": "3 orders", "tool_call_id": "c1", "name": "search"}
        ])
    );
    let options = &body["options"];
    assert_eq!(options["tools"][0]["function"]["name"], "search");
    assert_eq!(options["max_tokens"], 512);
    assert_eq!(options["enable_thinking"], false);
    assert_eq!(options["schema"], json!({"type": "object"}));
    assert_eq!(
        options["cache"], "system\nconversation-9",
        "the user and the conversation"
    );
    assert_eq!(
        options["cache_prefix"], "system",
        "the user alone: whose conversations may share what they start with"
    );
    // thinking from a reasoning level of medium or more, unless the model's api-config says
    let mut thinking = request.clone();
    thinking.reasoning = Some(ReasoningLevel::Medium);
    assert_eq!(encode(&thinking, &target(None))["options"]["enable_thinking"], true);
    let configured = target(Some(json!({"enable_thinking": false})));
    assert_eq!(encode(&thinking, &configured)["options"]["enable_thinking"], false);
    // a level's own options (Qwen4's reasoning effort): sent, and thinking with any effort but off
    let mut efforts = target(None);
    efforts
        .model
        .reasoning
        .insert(ReasoningLevel::Low, json!({"reasoning_effort": "low"}));
    efforts
        .model
        .reasoning
        .insert(ReasoningLevel::None, json!({"reasoning_effort": "off"}));
    efforts
        .model
        .reasoning
        .insert(ReasoningLevel::Max, json!({"reasoning_effort": "xhigh"}));
    for (level, effort, on) in [
        (ReasoningLevel::Low, "low", true),
        (ReasoningLevel::None, "off", false),
        (ReasoningLevel::Max, "xhigh", true),
    ] {
        let mut at = request.clone();
        at.reasoning = Some(level);
        let options = &encode(&at, &efforts)["options"];
        assert_eq!(options["reasoning_effort"], effort, "{level:?}");
        assert_eq!(options["enable_thinking"], on, "{level:?}");
    }
}
