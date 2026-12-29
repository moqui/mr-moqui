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
fn nemochonk_schema_keeps_markers_in_json_strings() {
    let mut parser = ScriptText::new(Some("mistral"), &json!({"schema":{"type":"object"}}));
    let mut pieces = Vec::new();
    let body = r#"{"value":"[THINK]text[/THINK]"}"#;
    parser.push(body, &mut pieces);
    parser.finish(&mut pieces);
    assert_eq!(pieces, [Piece::Text(body.into())]);
}

#[test]
fn nemochonk_streams_reasoning_then_reads_only_complete_calls_of_offered_tools() {
    let options = json!({"tools":[{"type":"function","function":{"name":"find"}}]});
    let input = r#"[THINK]plan[/THINK]Checking[TOOL_CALLS]find[ARGS]{"q":"[TOOL_CALLS]"}[TOOL_CALLS]find[ARGS]{}"#;
    for split in 0..=input.len() {
        let mut parser = ScriptText::new(Some("mistral"), &options);
        let mut pieces = Vec::new();
        parser.push(&input[..split], &mut pieces);
        parser.push(&input[split..], &mut pieces);
        parser.finish(&mut pieces);
        assert_eq!(parser.calls(), 2);
        assert_eq!(parser.finish_reason("stop"), "tool_calls");
        let mut thought = String::new();
        let mut answer = String::new();
        let mut calls = Vec::new();
        for piece in pieces {
            match piece {
                Piece::Reasoning(s) => thought.push_str(&s),
                Piece::Text(s) => answer.push_str(&s),
                Piece::Call { name, arguments } => {
                    assert_eq!(name, "find");
                    calls.push(arguments);
                }
            }
        }
        assert_eq!(thought, "plan");
        assert_eq!(answer, "Checking");
        assert_eq!(calls, [r#"{"q":"[TOOL_CALLS]"}"#, "{}"]);
    }
    for (opts, tail) in [
        (&options, "[TOOL_CALLS]other[ARGS]{}"),
        (&options, "[TOOL_CALLS]find[ARGS]{}[TOOL_CALLS]find[ARGS]{"),
        (&json!({}), "[TOOL_CALLS]find[ARGS]{}"),
    ] {
        let mut parser = ScriptText::new(Some("mistral"), opts);
        let mut pieces = Vec::new();
        parser.push("[THINK]private[/THINK]", &mut pieces);
        parser.push(tail, &mut pieces);
        parser.finish(&mut pieces);
        assert_eq!(parser.calls(), 0);
        assert_eq!(pieces, [Piece::Reasoning("private".into()), Piece::Text(tail.into())]);
    }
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

#[test]
fn glimmer_streams_recipient_channels_even_without_tools() {
    let raw = " to=self<|message|>plan<|eom|><|start|>assistant to=user<|message|>Hello 🌏<|eot|>";
    for (at, _) in raw.char_indices() {
        let mut reader = ScriptText::new(Some("atem"), &json!({}));
        let mut pieces = Vec::new();
        reader.push(&raw[..at], &mut pieces);
        reader.push(&raw[at..], &mut pieces);
        reader.finish(&mut pieces);
        let (mut reasoning, mut text) = (String::new(), String::new());
        for piece in pieces {
            match piece {
                Piece::Reasoning(s) => reasoning.push_str(&s),
                Piece::Text(s) => text.push_str(&s),
                Piece::Call { .. } => panic!("no tools offered"),
            }
        }
        assert_eq!((reasoning.as_str(), text.as_str()), ("plan", "Hello 🌏"));
    }
}

#[test]
fn atem_accepts_only_complete_calls_of_the_offered_recipient() {
    let input = r#" to=find<|message|><atem:function_calls>
<atem:invoke name="find">
<atem:parameter name="code">0123</atem:parameter>
<atem:parameter name="count">2</atem:parameter>
</atem:invoke>
</atem:function_calls>"#;
    let tools = json!({"tools": [{"function":{"name":"find","parameters":{"properties":{"code":{"type":"string"}}}}}]});
    let parse = |raw: &str, options: &serde_json::Value| {
        let mut reader = ScriptText::new(Some("atem"), options);
        let mut pieces = vec![];
        for ch in raw.chars() {
            reader.push(&ch.to_string(), &mut pieces);
        }
        reader.finish(&mut pieces);
        (reader.calls(), pieces)
    };
    let pair = format!("{input}<|eom|><|start|>assistant{input}");
    let (calls, pieces) = parse(&pair, &tools);
    assert_eq!(calls, 2);
    assert_eq!(
        pieces,
        vec![
            Piece::Call {
                name: "find".into(),
                arguments: json!({"code":"0123","count":2}).to_string()
            };
            2
        ]
    );
    assert_eq!(parse(input, &json!({})).0, 0);
    assert_eq!(parse(&input.replace("to=find", "find"), &tools).0, 0);
    assert_eq!(parse(&input.replace("to=find", "to=other"), &tools).0, 0);
    assert_eq!(parse(&input.replace("to=find", "to=user"), &tools).0, 0);
    assert_eq!(parse(&input.replace("</atem:invoke>", ""), &tools).0, 0);
}

#[test]
fn glimmer_schema_accepts_only_the_user_recipient() {
    let mut reader = ScriptText::new(Some("atem"), &json!({"schema":{"type":"object"}}));
    let mut out = Vec::new();
    reader.push(
        " to=self<|message|>plan<|eom|><|start|>assistant to=commentary<|message|>wait<|eom|>",
        &mut out,
    );
    reader.push(
        "<|start|>assistant bad<|message|>wrong<|eom|><|start|>assistant to=user<|message|>{}<|eot|>",
        &mut out,
    );
    reader.finish(&mut out);
    assert_eq!(out, vec![Piece::Reasoning("plan".into()), Piece::Text("{}".into())]);
}

#[test]
fn glimmer_reads_an_implicit_final_recipient_and_preserves_raw_string_arguments() {
    let mut reader = ScriptText::new(Some("atem"), &json!({"schema":{"type":"object"}}));
    let mut pieces = vec![];
    reader.push(
        " to=self<|message|>plan<|eom|><|start|>assistant<|message|>{}<|eot|>bad",
        &mut pieces,
    );
    reader.finish(&mut pieces);
    assert_eq!(pieces, [Piece::Reasoning("plan".into()), Piece::Text("{}".into())]);

    let options = json!({"tools":[{"function":{"name":"find","parameters":{"properties":{
        "code":{"type":["string","null"]}, "id":{"anyOf":[{"type":"integer"},{"type":"string"}]},
        "key":{"enum":["true","false"]}, "items":{"type":"array"}
    }}}}]});
    let mut reader = ScriptText::new(Some("atem"), &options);
    let mut pieces = vec![];
    reader.push(
        r#" to=find<|message|><atem:function_calls>
<atem:invoke name="find">
<atem:parameter name="code">null</atem:parameter>
<atem:parameter name="id"> 123 </atem:parameter>
<atem:parameter name="key">true</atem:parameter>
<atem:parameter name="items">[1,false]</atem:parameter>
</atem:invoke>
</atem:function_calls>"#,
        &mut pieces,
    );
    reader.finish(&mut pieces);
    assert_eq!(
        pieces,
        [Piece::Call {
            name: "find".into(),
            arguments: json!({"code":"null","id":" 123 ","key":"true","items":[1,false]}).to_string(),
        }]
    );
}
