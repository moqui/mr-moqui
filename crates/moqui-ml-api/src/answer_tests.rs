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

use serde_json::{json, Value as Json};

use super::*;
use crate::chat::Choice;

fn search_tool() -> Json {
    json!({"type": "function", "function": {"name": "find_orders", "description": "Finds orders",
        "parameters": {"type": "object", "properties": {"status": {"type": "string"}}}}})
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

/// A required call's JSON reply is read as the call, and without parallel calls only the first call is passed on.
#[test]
fn the_shaper_reads_a_required_call_and_one_call_without_parallel() {
    let mut shaper = Shaper::new(&ask_of(Choice::Required, true));
    let mut out = Vec::new();
    for delta in ["{\"name\": \"find_", "orders\", \"arguments\": {\"status\": \"open\"}}"] {
        shaper.push(Event::Text(delta.to_string()), &mut out);
    }
    shaper.push(Event::Finish(Finish::Stop), &mut out);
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
            Event::ToolStart {
                id: format!("c{index}"),
                name: "find_orders".to_string(),
            },
            &mut out,
        );
        shaper.push(Event::ToolArgs("{}".to_string()), &mut out);
        shaper.push(Event::ToolEnd, &mut out);
    }
    shaper.push(Event::Finish(Finish::ToolCalls), &mut out);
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

/// A Chat Completions stream: the role's chunk first, each piece's delta (reasoning, text, a call and its arguments),
/// the finish, the usage chunk asked for, and `[DONE]`; the whole answer of the same pieces.
#[test]
fn chat_completions_chunks_and_the_whole_answer() {
    let pieces = [
        Out::Reasoning("Thinking.".to_string()),
        Out::Text("Here.".to_string()),
        Out::Call {
            index: 0,
            id: "c1".to_string(),
            name: "find_orders".to_string(),
        },
        Out::Args {
            index: 0,
            delta: "{}".to_string(),
        },
    ];
    let usage = Usage {
        input: 7,
        cached_input: 2,
        output: 5,
        reasoning: 1,
        ..Usage::default()
    };
    let mut chunks = ChatChunks::new("m", true);
    let mut text: String = pieces.iter().flat_map(|piece| chunks.piece(piece)).collect();
    text.extend(chunks.end(&Finish::ToolCalls, &usage));
    let frames = frames(&text);
    assert_eq!(
        frames[0].1["choices"][0]["delta"],
        json!({"role": "assistant", "content": ""})
    );
    assert_eq!(frames[1].1["choices"][0]["delta"]["reasoning_content"], "Thinking.");
    assert_eq!(frames[2].1["choices"][0]["delta"]["content"], "Here.");
    assert_eq!(frames[3].1["choices"][0]["delta"]["tool_calls"][0]["id"], "c1");
    assert_eq!(
        frames[4].1["choices"][0]["delta"]["tool_calls"][0]["function"]["arguments"],
        "{}"
    );
    assert_eq!(frames[5].1["choices"][0]["finish_reason"], "tool_calls");
    assert!(
        frames[5].1["usage"].is_null(),
        "usage null on the others: {:?}",
        frames[5]
    );
    assert_eq!(frames[6].1["usage"]["total_tokens"], 12);
    assert_eq!(frames[6].1["usage"]["prompt_tokens_details"]["cached_tokens"], 2);
    assert_eq!(frames[7].1, Json::String("[DONE]".to_string()));
    assert_eq!(frames.len(), 8);

    let mut collected = Collected::default();
    for piece in &pieces {
        collected.add(piece);
    }
    let whole = chat_whole("m", &collected, &Finish::ToolCalls, &usage);
    let message = &whole["choices"][0]["message"];
    assert_eq!(
        (message["content"].as_str(), message["reasoning_content"].as_str()),
        (Some("Here."), Some("Thinking."))
    );
    assert_eq!(message["tool_calls"][0]["function"]["name"], "find_orders");
    assert_eq!(whole["choices"][0]["finish_reason"], "tool_calls");
}

/// A Responses stream: `response.created` and `in_progress`, an item a piece kind (reasoning, message, call) opened
/// and closed, then `response.completed`, or `response.incomplete` for a reply its limit cut; a failure's `error` and
/// `response.failed`; the whole response of the same pieces.
#[test]
fn responses_events_and_the_whole_response() {
    let pieces = [Out::Reasoning("Hm.".to_string()), Out::Text("Hi.".to_string())];
    let mut events = ResponseEvents::new("m");
    let mut text: String = pieces.iter().flat_map(|piece| events.piece(piece)).collect();
    text.extend(events.end(&Finish::Length, &Usage::default()));
    let kinds: Vec<String> = frames(&text).into_iter().filter_map(|(kind, _)| kind).collect();
    assert_eq!(
        kinds,
        [
            "response.created",
            "response.in_progress",
            "response.output_item.added",
            "response.reasoning_text.delta",
            "response.reasoning_text.done",
            "response.output_item.done",
            "response.output_item.added",
            "response.content_part.added",
            "response.output_text.delta",
            "response.output_text.done",
            "response.content_part.done",
            "response.output_item.done",
            "response.incomplete",
        ]
    );
    let last = frames(&text).pop().unwrap().1;
    assert_eq!(last["response"]["incomplete_details"]["reason"], "max_output_tokens");
    assert_eq!(last["response"]["output"].as_array().map(Vec::len), Some(2));

    let mut failing = ResponseEvents::new("m");
    let error = crate::ApiError::invalid(Some("messages"), "context_length_exceeded", "too long");
    let failed = frames(&failing.fail(&error).concat());
    assert_eq!(failed.last().unwrap().0.as_deref(), Some("response.failed"));
    assert_eq!(failed[failed.len() - 2].1["code"], "context_length_exceeded");

    // Chat Completions' failure: the error's body as one frame, no [DONE]
    assert_eq!(
        ChatChunks::new("m", false).fail(&error),
        vec![format!("data: {}\n\n", error.json())]
    );

    let whole = ResponseEvents::new("m").whole(&pieces, &Finish::Stop, &Usage::default());
    assert_eq!(whole["status"], "completed");
    assert_eq!(whole["output"][1]["content"][0]["text"], "Hi.");
}
