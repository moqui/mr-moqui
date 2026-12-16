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
//! A note of the server's in the history ([`Message::note`]) on each wire: joined to the user's message it follows, a
//! message of its own after a tool result, and never the message the tail goes on.

use serde_json::{json, Value as Json};

use super::{anthropic::AnthropicMessages, chat_completions::ChatCompletions, responses::Responses};
use super::{Message, ModelRequest, Protocol, ToolCall};
use crate::conf::{EndpointConf, ModelConf, ProtocolId, ReasoningLevel};
use crate::registry::Target;

const NOTE: &str = "<mode name=\"plan\">rules</mode>";
const MANUAL: &str = "<mode name=\"manual\">off</mode>";

fn target(protocol: ProtocolId) -> Target {
    Target {
        endpoint: EndpointConf::new("e", protocol, "https://fixture.llm.test/"),
        model: ModelConf::new("m", "e", "model-1"),
        reasoning: ReasoningLevel::None,
        feature: None,
        fell_back_from: None,
    }
}

fn note(text: &str) -> Message {
    Message {
        note: true,
        ..Message::user(text)
    }
}

/// The user's message with the note of Plan, a call with its result, then the note of Manual.
fn request() -> ModelRequest {
    let call = ToolCall {
        id: "c1".to_string(),
        name: "data".to_string(),
        arguments: json!({}),
    };
    ModelRequest {
        history: vec![
            Message::user("Rename them"),
            note(NOTE),
            Message {
                tool_calls: vec![call],
                ..Message::assistant("")
            },
            Message::tool_result("c1", "data", "3 rows"),
            note(MANUAL),
        ],
        tail: Some("<context>page</context>".to_string()),
        ..ModelRequest::default()
    }
}

fn roles(messages: &Json) -> Vec<(&str, String)> {
    messages
        .as_array()
        .unwrap()
        .iter()
        .map(|message| {
            let content = match &message["content"] {
                Json::String(text) => text.clone(),
                other => other.to_string(),
            };
            (message["role"].as_str().unwrap_or_default(), content)
        })
        .collect()
}

#[test]
fn a_note_is_at_its_place_on_every_wire() {
    let request = request();
    let user = format!("Rename them\n\n<context>page</context>\n\n{NOTE}");
    let chat = ChatCompletions
        .encode(&request, &target(ProtocolId::ChatCompletions))
        .unwrap()
        .body;
    let local = crate::local::chat::encode(&request, &target(ProtocolId::ChatCompletions));
    for body in [&chat, &local] {
        let sent = roles(&body["messages"]);
        assert_eq!(sent.len(), 4, "{sent:?}");
        assert_eq!(sent[0], ("user", user.clone()));
        assert_eq!((sent[1].0, sent[2].0), ("assistant", "tool"));
        assert_eq!(sent[3], ("user", MANUAL.to_string()));
    }

    let body = AnthropicMessages
        .encode(&request, &target(ProtocolId::AnthropicMessages))
        .unwrap()
        .body;
    let messages = body["messages"].as_array().unwrap();
    assert_eq!(messages.len(), 3, "{body}");
    assert_eq!(messages[0]["content"][1]["text"], NOTE);
    assert_eq!(messages[2]["content"][0]["type"], "tool_result");
    assert_eq!(messages[2]["content"][1]["text"], MANUAL);

    let body = Responses.encode(&request, &target(ProtocolId::Responses)).unwrap().body;
    let input = body["input"].as_array().unwrap();
    assert_eq!(input[0]["content"], "Rename them\n\n<context>page</context>");
    assert_eq!(
        (&input[1]["content"], &input[4]["content"]),
        (&json!(NOTE), &json!(MANUAL)),
        "{body}"
    );

    let json_mode = crate::json_mode::to_json_mode(&request).history;
    assert_eq!(json_mode.len(), 3, "{json_mode:?}");
    assert_eq!(json_mode[0].text, user);
    assert!(json_mode[2].text.contains("3 rows") && json_mode[2].text.ends_with(MANUAL));
}
