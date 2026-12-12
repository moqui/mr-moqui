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

use serde_json::json;

use super::{events, finish_of, CallIds, Generated, ScriptText};
use crate::answer::{Event, Finish, Usage};
use crate::tool_text::Piece;

#[test]
fn the_scripts_answer_is_read_with_its_usage_and_a_stop_by_default() {
    let generated = Generated::of(&json!({"text": "hi", "finish": "length",
        "usage": {"input": 7, "cached": 3, "output": 2, "reasoning": 1}, "timings": {"first_token_ms": 40}}));
    assert_eq!(generated.text, "hi");
    assert_eq!(generated.finish, "length");
    assert_eq!(generated.first_token_ms, Some(40));
    assert_eq!(
        generated.usage(),
        Usage {
            input: 7,
            cached_input: 3,
            cache_write: 0,
            output: 2,
            reasoning: 1
        }
    );
    assert_eq!(Generated::of(&json!({})).finish, "stop");
    assert_eq!(finish_of("length"), Finish::Length);
    assert_eq!(finish_of("eos"), Finish::Stop);
}

#[test]
fn calls_are_read_only_when_tools_are_offered_and_a_stop_after_one_is_tool_calls() {
    let call = r#"<tool_call>{"name": "f", "arguments": {"a": 1}}</tool_call>"#;
    let tools = json!({"tools": [{"type": "function", "function": {"name": "f", "parameters": {}}}]});
    let mut offered = ScriptText::new(Some("hermes"), &tools);
    let mut pieces = Vec::new();
    offered.push(call, &mut pieces);
    offered.finish(&mut pieces);
    assert_eq!(offered.calls(), 1);
    assert_eq!(offered.finish_reason("stop"), "tool_calls");
    assert_eq!(offered.finish_reason("length"), "length");
    let mut ids = CallIds::new();
    let mut out = Vec::new();
    events(pieces, &mut ids, &mut out);
    assert_eq!(
        out,
        vec![
            Event::ToolStart {
                id: format!("call_{}_0", ids.prefix()),
                name: "f".to_string()
            },
            Event::ToolArgs(r#"{"a":1}"#.to_string()),
            Event::ToolEnd,
        ]
    );
    // no tools offered: the same text is text, even for a Llama 3 model
    let mut plain = ScriptText::new(Some("llama3"), &json!({}));
    let mut pieces = Vec::new();
    plain.push(call, &mut pieces);
    plain.finish(&mut pieces);
    assert_eq!(plain.calls(), 0);
    assert_eq!(pieces, vec![Piece::Text(call.to_string())]);
    assert_eq!(plain.finish_reason("stop"), "stop");
}
