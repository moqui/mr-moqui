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
//! Pictures in a gateway call (docs/ai/Gateway.md, What passes): inline ones only, on every endpoint, so no server
//! fetches an address for a caller; not for a model that is known not to see; and counted by their size in the quotas' reserve, not by
//! their base64.

use base64::Engine as _;
use moqui_core::service::model_image;
use serde_json::{Map, Value as Json};

use super::{invalid, Prepared, Reply};
use crate::images::tokens::ImageRule;
use crate::registry::Target;

/// The fields of a request with content parts.
const PARTS_FIELDS: [&str; 2] = ["messages", "input"];

/// The items of a Responses `input` that are calls the model made, or lists of tools it was given. They are sent back
/// as they were, and the addresses in them (the page a web search opened, a tool schema's `$schema`) are no content a
/// server fetches.
const CALL_ITEMS: [&str; 13] = [
    "apply_patch_call",
    "code_interpreter_call",
    "computer_call",
    "custom_tool_call",
    "file_search_call",
    "function_call",
    "image_generation_call",
    "local_shell_call",
    "mcp_call",
    "mcp_list_tools",
    "shell_call",
    "tool_search_output",
    "web_search_call",
];

/// Whether an item of `input` is a call the model made, and nothing else: one with a role or content is a message too
/// for a server that does not look at its type, whatever that says.
fn is_call(item: &Json) -> bool {
    let kind = item.get("type").and_then(Json::as_str).unwrap_or_default();
    CALL_ITEMS.contains(&kind) && item.get("role").is_none() && item.get("content").is_none()
}

/// Call `seen` with each object in the content of `fields`, walked with a stack of its own. The `annotations` of an
/// earlier answer (its links and the files it cites) and the calls it made ([`is_call`]) are left out.
fn each_object<'a>(fields: &'a Map<String, Json>, mut seen: impl FnMut(&'a Map<String, Json>)) {
    let mut pending: Vec<&Json> = Vec::new();
    for key in PARTS_FIELDS {
        match fields.get(key) {
            Some(Json::Array(items)) if key == "input" => pending.extend(items.iter().filter(|item| !is_call(item))),
            Some(value) => pending.push(value),
            None => {}
        }
    }
    while let Some(value) = pending.pop() {
        match value {
            Json::Object(object) => {
                seen(object);
                let content = object.iter().filter(|(key, _)| key.as_str() != "annotations");
                pending.extend(content.map(|(_, value)| value));
            }
            Json::Array(items) => pending.extend(items),
            _ => {}
        }
    }
}

/// The fields of a message, a part or an item whose text is the conversation's own, which may be or hold an address:
/// the model reads it as words. A string under any other name is a value for the model's server.
const TEXT_KEYS: [&str; 18] = [
    "arguments",
    "code",
    "content",
    "description",
    "error",
    "input",
    "instructions",
    "logs",
    "message",
    "output",
    "reason",
    "reasoning",
    "reasoning_content",
    "refusal",
    "stderr",
    "stdout",
    "summary",
    "text",
];

/// Whether `text` is an address a server could fetch: `scheme://...`, `//host...`, or one of the usual schemes with no
/// slashes. An id with a colon in it (`functions.search:0`) is none.
fn is_address(text: &str) -> bool {
    if text.starts_with("//") {
        return true;
    }
    text.split_once(':').is_some_and(|(scheme, rest)| {
        scheme.starts_with(|first: char| first.is_ascii_alphabetic())
            && scheme.chars().all(|c| c.is_ascii_alphanumeric() || "+-.".contains(c))
            && (rest.starts_with("//")
                || ["http", "https", "ftp", "file"]
                    .iter()
                    .any(|usual| scheme.eq_ignore_ascii_case(usual)))
    })
}

/// Whether the string `text` under `key` names content that is not in the request itself. A `..url` or `..uri` is
/// inline only as `data:`; a `file_id` is a file kept at the provider under the server's account; under any other name
/// but the conversation's own text ([`TEXT_KEYS`]) an address is refused, whatever the part's type calls it.
fn is_remote(key: &str, text: &str) -> bool {
    let (key, text) = (key.to_ascii_lowercase(), text.trim_start());
    if key.ends_with("url") || key.ends_with("uri") {
        return !text
            .get(.."data:".len())
            .is_some_and(|start| start.eq_ignore_ascii_case("data:"));
    }
    key.ends_with("file_id") || (!TEXT_KEYS.contains(&key.as_str()) && is_address(text))
}

/// The first string in `value` (itself, or in its lists) that is remote under `key`; an object's own are its fields'.
fn remote_in<'a>(key: &str, value: &'a Json) -> Option<&'a str> {
    match value {
        Json::String(text) => is_remote(key, text).then_some(text.as_str()),
        Json::Array(items) => items.iter().find_map(|item| remote_in(key, item)),
        _ => None,
    }
}

/// What names content that is not in the request itself ([`is_remote`]), if anything does.
fn remote_content(fields: &Map<String, Json>) -> Option<String> {
    let mut found = None;
    each_object(fields, |object| {
        if found.is_none() {
            found = object.iter().find_map(|(key, value)| remote_in(key, value));
        }
    });
    found.map(str::to_string)
}

/// The `data:` URLs of the image parts of `fields` (`image_url`, a string or an object's `url`).
fn inline_images(fields: &Map<String, Json>) -> Vec<&str> {
    let mut images = Vec::new();
    each_object(fields, |object| {
        images.extend(object.get("image_url").and_then(moqui_ml_api::request::inline_image));
    });
    images
}

/// Why a call's content does not go to `target`, under the alias `alias`: some of it is not inline, or it has an image
/// and a verdict says that the model does not see. With no verdict it goes: the caller chose the model, and its server
/// answers for it. A model on the built-in engine says itself whether it sees.
pub(super) fn refusal(prepared: &Prepared, target: &Target, alias: &str) -> Option<Reply> {
    let refused = |message: &str| {
        let param = if prepared.fields.contains_key("messages") {
            "messages"
        } else {
            "input"
        };
        Some(invalid(Some(param), "unsupported_content", message))
    };
    if let Some(named) = remote_content(&prepared.fields) {
        return refused(&format!(
            "a content part may be inline (data:) only, not {}: nothing is fetched for a caller",
            named.chars().take(100).collect::<String>()
        ));
    }
    let local = crate::local::is_local(target);
    if !(local || target.model.behavior.vision == Some(false)) || inline_images(&prepared.fields).is_empty() {
        return None;
    }
    let why = match target.model.behavior.vision {
        Some(false) => String::new(),
        _ => format!(": {}", crate::local::blind(target)?),
    };
    refused(&format!("model {alias} does not see images{why}"))
}

/// The tokens of the request's inline images by `target`'s rule ([`ImageRule`]). One whose size cannot be read counts
/// as the largest.
pub(super) fn tokens(fields: &Map<String, Json>, target: &Target) -> u64 {
    let images = inline_images(fields);
    if images.is_empty() {
        return 0;
    }
    let rule = ImageRule::of(target);
    images
        .into_iter()
        .map(|url| {
            let size = url
                .split_once(";base64,")
                .and_then(|(_, data)| base64::engine::general_purpose::STANDARD.decode(data).ok())
                .and_then(|bytes| model_image::size_of(&bytes));
            let (width, height) = size.unwrap_or((u32::MAX, u32::MAX));
            rule.as_sent(width, height)
        })
        .sum()
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    /// SEC-AI-100: a content part's url that is not inline is found wherever it sits in the request (a chat message's
    /// image_url, a responses input's file_url), so a model server on the private network is never handed one to fetch.
    #[test]
    fn a_remote_content_url_is_found_and_an_inline_one_is_not() {
        let fields = |value: serde_json::Value| value.as_object().unwrap().clone();
        let inline = fields(json!({"messages": [{"role": "user", "content": [
            {"type": "text", "text": "see https://example.com in text"},
            {"type": "image_url", "image_url": {"url": "data:image/png;base64,AAAA"}}]}]}));
        assert_eq!(remote_content(&inline), None);
        let chat = fields(json!({"messages": [{"role": "user", "content": [
            {"type": "image_url", "image_url": {"url": "http://10.0.0.5/admin"}}]}]}));
        assert_eq!(remote_content(&chat).as_deref(), Some("http://10.0.0.5/admin"));
        let responses = fields(json!({"input": [{"role": "user", "content": [
            {"type": "input_file", "file_url": "http://169.254.169.254/latest/meta-data"}]}]}));
        assert_eq!(
            remote_content(&responses).as_deref(),
            Some("http://169.254.169.254/latest/meta-data")
        );
    }

    /// The parts of both APIs' ordinary requests go: text that is or holds an address, a file and audio given inline, a
    /// tool call and its result, a tool's list with its schema, a model's own ids and sealed reasoning.
    #[test]
    fn ordinary_parts_are_inline() {
        for body in [
            json!({"messages": [
                {"role": "system", "content": "https://example.com is ours"},
                {"role": "user", "name": "ann", "content": [
                    {"type": "text", "text": "https://example.com/a"},
                    {"type": "input_audio", "input_audio": {"data": "AAAA", "format": "wav"}},
                    {"type": "file", "file": {"filename": "a.pdf", "file_data": "data:application/pdf;base64,AAAA"}}]},
                {"role": "assistant", "content": null, "reasoning_content": "https://example.com", "tool_calls": [
                    {"id": "functions.open:0", "type": "function",
                        "function": {"name": "open", "arguments": "https://example.com"}}]},
                {"role": "tool", "tool_call_id": "functions.open:0", "content": "https://example.com/b"}]}),
            json!({"input": "https://example.com"}),
            json!({"input": [
                {"type": "mcp_list_tools", "server_label": "docs", "tools": [
                    {"name": "find", "input_schema": {"$schema": "https://json-schema.org/draft/2020-12/schema"}}]},
                {"type": "reasoning", "id": "rs_1", "encrypted_content": "gAAAA==",
                    "summary": [{"type": "summary_text", "text": "https://example.com"}]},
                {"type": "function_call_output", "call_id": "call_1", "output": "https://example.com"},
                {"type": "shell_call_output", "call_id": "call_2", "output": [
                    {"stdout": "https://example.com", "stderr": "", "outcome": {"type": "exit", "exit_code": 0}}]}]}),
        ] {
            assert_eq!(remote_content(body.as_object().unwrap()), None, "{body}");
        }
    }

    /// Media is inline under every name a part has for it: `data:` or base64 goes, an address does not.
    #[test]
    fn media_of_any_part_type_is_inline_only() {
        let part = |key: &str, value: Json| {
            let body = json!({"messages": [{"role": "user", "content": [{"type": "media", key: value}]}]});
            remote_content(body.as_object().unwrap()).is_none()
        };
        for key in ["audio_url", "video_url", "video", "source"] {
            assert!(part(key, json!("data:video/mp4;base64,AAAA")), "{key}");
            assert!(!part(key, json!("https://example.com/a.mp4")), "{key}");
        }
        assert!(part("video", json!(["data:image/png;base64,AA", "AAAA"])));
        assert!(!part("video", json!(["https://example.com/1.png"])));
    }

    /// The links an assistant's answer cites go back with it, on either API.
    #[test]
    fn a_replayed_answer_keeps_its_links() {
        let fields = |value: Json| value.as_object().unwrap().clone();
        let chat = fields(
            json!({"messages": [{"role": "assistant", "content": "See it.", "annotations":
            [{"type": "url_citation", "url_citation": {"url": "https://example.com", "title": "It"}}]}]}),
        );
        let responses = fields(json!({"input": [
            {"type": "web_search_call", "id": "w1", "action": {"type": "open_page", "url": "https://example.com"}},
            {"type": "message", "role": "assistant", "content": [{"type": "output_text", "text": "See it.",
                "annotations": [{"type": "url_citation", "url": "https://example.com"},
                    {"type": "file_citation", "file_id": "file-1"}]}]}]}));
        assert_eq!((remote_content(&chat), remote_content(&responses)), (None, None));
    }

    /// SEC-AI-100: a message is read whatever its `type` says: only a call the model made, which has no content, is left
    /// out, and only where calls are.
    #[test]
    fn a_message_that_says_it_is_a_call_is_read() {
        let part = json!({"type": "input_image", "image_url": "http://10.0.0.1/x.png"});
        for body in [
            json!({"messages": [{"role": "user", "type": "x_call", "content": [part]}]}),
            json!({"messages": [{"role": "user", "type": "web_search_call", "content": [part]}]}),
            json!({"messages": [{"type": "web_search_call", "parts": [part]}]}),
            json!({"input": [{"role": "user", "type": "web_search_call", "content": [part]}]}),
            json!({"input": [{"type": "web_search_call", "content": [part]}]}),
            json!({"input": [{"role": "user", "content": [{"type": "web_search_call", "image_url": "http://10.0.0.1/x.png"}]}]}),
            json!({"input": {"type": "web_search_call", "image_url": "http://10.0.0.1/x.png"}}),
        ] {
            let found = remote_content(body.as_object().unwrap());
            assert_eq!(found.as_deref(), Some("http://10.0.0.1/x.png"), "{body}");
        }
    }

    /// An image costs its size, not its base64, and goes to a model unless a verdict says it does not see.
    #[test]
    fn an_image_counts_by_its_size_and_is_refused_for_a_model_that_does_not_see() {
        let picture = include_bytes!("../images/probe.png");
        let url = format!(
            "Data:image/png;base64,{}",
            base64::engine::general_purpose::STANDARD.encode(picture)
        );
        let chat = json!({"model": "m", "messages": [{"role": "user", "content": [
            {"type": "text", "text": "hi"}, {"type": "image_url", "image_url": {"url": url}}]}]});
        let responses = json!({"model": "m", "input": [{"role": "user", "content": [
            {"type": "input_text", "text": "hi"}, {"type": "input_image", "image_url": url}]}]});
        let mut target = super::super::tests::target();
        for (kind, body) in [
            (super::super::Kind::Chat, chat),
            (super::super::Kind::Responses, responses),
        ] {
            target.model.behavior.vision = Some(false);
            let call = super::super::prepare(kind, body.to_string().as_bytes()).unwrap();
            assert!(call.prompt_chars < 60, "no base64: {}", call.prompt_chars);
            // 320 by 120 pixels in patches of 32
            assert_eq!(tokens(&call.fields, &target), 10 * 4);
            let refused = refusal(&call, &target, "m").unwrap();
            assert!(
                refused.status == 400 && refused.body.contains("does not see images"),
                "{}",
                refused.body
            );
            target.model.behavior.vision = None;
            assert!(refusal(&call, &target, "m").is_none());
            // and the content log has neither
            let logged = crate::images::send::logged(&Json::Object(call.fields)).to_string();
            assert!(logged.contains("[image/png, ") && logged.len() < 300, "{logged}");
        }
    }
}
