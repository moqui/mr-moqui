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

fn refused(kind: Kind, body: Json) -> (u16, Json) {
    let error = prepare(kind, body.to_string().as_bytes()).unwrap_err();
    (error.status, error.json())
}

#[test]
fn only_the_allowlisted_fields_pass_and_tools_are_functions() {
    let ok = prepare(
        Kind::Chat,
        json!({"model": "fast", "messages": [{"role": "user", "content": "hi"}], "stream": true,
            "stream_options": {"include_usage": false}, "temperature": 0.2, "reasoning_effort": "high", "n": 1,
            "tools": [{"type": "function", "function": {"name": "lookup", "parameters": {"type": "object"}}}]})
        .to_string()
        .as_bytes(),
    )
    .unwrap();
    assert_eq!(ok.model, "fast");
    assert!(ok.stream && !ok.include_usage);
    assert_eq!(ok.effort, Some(Effort::High));
    assert!(!ok.fields.contains_key("model") && !ok.fields.contains_key("stream_options"));
    assert!(
        ok.prompt_chars > "userhi".len(),
        "the tools count too: {}",
        ok.prompt_chars
    );

    // an inline image is not text: its base64 is not counted, and text that only looks like one is
    let image = json!({"type": "image_url", "image_url": {"url": "data:image/png;base64,AAAAAAAA"}});
    let text = json!({"type": "text", "text": "data:image/png;base64,AAAAAAAA"});
    let chars = |part: &Json| string_chars(&json!([part]));
    assert_eq!((chars(&image), chars(&text)), ("image_url".len(), "text".len() + 30));
    // a call's arguments count alike as an object and as its text: the prompt has all of them
    let arguments = json!({"rows": [1, 2.5, true], "image_url": "data:image/png;base64,AAAAAAAA"});
    let call = |arguments: Json| json!({"function": {"name": "add", "arguments": arguments}});
    assert_eq!(
        chars(&call(arguments.clone())),
        chars(&call(json!(arguments.to_string())))
    );

    let (status, body) = refused(
        Kind::Chat,
        json!({"model": "fast", "messages": [{"role": "user"}], "base_url": "http://x"}),
    );
    assert_eq!(
        (status, body["error"]["code"].as_str(), body["error"]["param"].as_str()),
        (400, Some("unsupported_parameter"), Some("base_url"))
    );
    // an effort OpenAI has no name for is refused, as OpenAI refuses one
    let (status, body) = refused(
        Kind::Chat,
        json!({"model": "fast", "messages": [{"role": "user"}], "reasoning_effort": "off"}),
    );
    assert_eq!(
        (status, body["error"]["code"].as_str(), body["error"]["param"].as_str()),
        (400, Some("invalid_value"), Some("reasoning_effort"))
    );
    let (_, body) = refused(
        Kind::Responses,
        json!({"model": "fast", "input": "hi", "reasoning": {"effort": 3}}),
    );
    assert_eq!(body["error"]["param"], "reasoning.effort");
    let (_, body) = refused(
        Kind::Chat,
        json!({"model": "fast", "messages": [{"role": "user"}], "web_search_options": {}}),
    );
    assert_eq!(body["error"]["param"], "web_search_options");
    let (_, body) = refused(
        Kind::Chat,
        json!({"model": "fast", "messages": [{"role": "user"}], "tools": [{"type": "web_search"}]}),
    );
    assert_eq!(body["error"]["code"], "unsupported_tool");
    let (_, body) = refused(Kind::Chat, json!({"model": "fast", "messages": []}));
    assert_eq!(body["error"]["param"], "messages");
    let (_, body) = refused(Kind::Chat, json!({"messages": [{"role": "user"}]}));
    assert_eq!(body["error"]["param"], "model");
    let (_, body) = refused(
        Kind::Chat,
        json!({"model": "m", "messages": [{"role": "user"}], "stream_options": {"include_obfuscation": true}}),
    );
    assert_eq!(body["error"]["param"], "stream_options");
    // one choice a call, and output limits that are whole numbers
    let (_, body) = refused(
        Kind::Chat,
        json!({"model": "m", "messages": [{"role": "user"}], "n": 8}),
    );
    assert_eq!(
        (body["error"]["param"].as_str(), body["error"]["code"].as_str()),
        (Some("n"), Some("unsupported_value"))
    );
    let (_, body) = refused(
        Kind::Chat,
        json!({"model": "m", "messages": [{"role": "user"}], "max_tokens": -1}),
    );
    assert_eq!(body["error"]["param"], "max_tokens");
    let (_, body) = refused(
        Kind::Responses,
        json!({"model": "m", "input": "x", "previous_response_id": "r1"}),
    );
    assert!(body["error"]["message"].as_str().unwrap().contains("store: false"));
    let (_, body) = refused(Kind::Responses, json!({"model": "m", "input": "x", "store": true}));
    assert_eq!(body["error"]["param"], "store");
    let (_, body) = refused(
        Kind::Responses,
        json!({"model": "m", "input": "x", "tools": [{"type": "mcp", "server_url": "x"}]}),
    );
    assert_eq!(body["error"]["code"], "unsupported_tool");
    let (_, body) = refused(Kind::Embeddings, json!({"model": "m", "input": "x", "stream": true}));
    assert_eq!(body["error"]["param"], "stream");
    assert_eq!(refused(Kind::Chat, json!([1])).0, 400);
}

/// A speech request's JSON: its text, voice, format and speed checked; the text counts as its prompt.
#[test]
fn a_speech_request_is_checked() {
    let ok = prepare(
        Kind::Speech,
        json!({"model": "tts", "input": "Hello there", "voice": "fake-a", "response_format": "pcm", "speed": 1.5})
            .to_string()
            .as_bytes(),
    )
    .unwrap();
    assert_eq!((ok.model.as_str(), ok.prompt_chars), ("tts", 11));
    let speech = crate::audio::Speech::of(&ok.fields);
    assert_eq!(
        (speech.text, speech.voice, speech.speed, speech.format),
        (
            "Hello there",
            Some("fake-a"),
            Some(1.5),
            crate::audio::SpeechFormat::Pcm
        )
    );
    for (body, param) in [
        (json!({"model": "tts"}), "input"),
        (json!({"model": "tts", "input": "  "}), "input"),
        (
            json!({"model": "tts", "input": "x".repeat(crate::audio::MAX_SPEECH_CHARS + 1)}),
            "input",
        ),
        (json!({"model": "tts", "input": "hi", "voice": "../etc"}), "voice"),
        (json!({"model": "tts", "input": "hi", "voice": "a:b"}), "voice"),
        (
            json!({"model": "tts", "input": "hi", "response_format": "ulaw"}),
            "response_format",
        ),
        (json!({"model": "tts", "input": "hi", "speed": 9}), "speed"),
        (json!({"model": "tts", "input": "hi", "stream": true}), "stream"),
        (
            json!({"model": "tts", "input": "hi", "instructions": "x"}),
            "instructions",
        ),
    ] {
        let (status, refusal) = refused(Kind::Speech, body);
        assert_eq!(
            (status, refusal["error"]["param"].as_str()),
            (400, Some(param)),
            "{refusal}"
        );
    }
    // a transcription is never JSON
    assert_eq!(refused(Kind::Transcriptions, json!({"model": "stt"})).0, 400);
}

/// The output limit asked for is the most of the API's limit fields; set, it is the API's own field alone.
#[test]
fn the_output_limit_is_read_and_set() {
    let mut fields = json!({"max_tokens": 10, "max_completion_tokens": 30})
        .as_object()
        .unwrap()
        .clone();
    assert_eq!(asked_output(&fields), Some(30));
    set_output_limit(Kind::Responses, &mut fields, 20);
    assert_eq!(Json::Object(fields), json!({"max_output_tokens": 20}));
}
