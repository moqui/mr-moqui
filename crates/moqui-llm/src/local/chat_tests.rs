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
            {"role": "assistant", "content": "Looking.", "tool_calls": [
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
