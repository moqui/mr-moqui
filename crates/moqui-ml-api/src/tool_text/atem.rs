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

//! Muse Glimmer assistant messages. Each new recipient selects its own channel. Tool calls are
//! accepted only for a complete invocation that agrees with both the recipient and the offered tools.

use super::{partial_tag, Json, Map, Piece, ToolText};

const START: &str = "<|start|>assistant";
const MESSAGE: &str = "<|message|>";
const END: &str = "<|eom|>";
const STOP: &str = "<|eot|>";

/// ATEM writes raw, unquoted text for any parameter that can be a string. In particular, do
/// not turn an identifier like "123", "null" or "true" into a number, null or a boolean.
pub(super) fn string_parameter(schema: &Json) -> bool {
    let kind = &schema["type"];
    kind == "string"
        || kind.as_array().is_some_and(|types| types.iter().any(|t| t == "string"))
        || schema["const"].is_string()
        || schema["enum"]
            .as_array()
            .is_some_and(|values| values.iter().any(Json::is_string))
        || ["oneOf", "anyOf"].iter().any(|&key| {
            schema[key]
                .as_array()
                .is_some_and(|options| options.iter().any(string_parameter))
        })
}

#[derive(Default, Debug)]
pub(super) enum Channel {
    #[default]
    Header,
    Reasoning,
    Text,
    Ignore,
    Tool {
        name: String,
        body: String,
    },
    Done,
}

impl ToolText {
    pub(super) fn atem(&mut self, end: bool, out: &mut Vec<Piece>) {
        loop {
            if matches!(self.channel, Channel::Done) {
                self.buffer.clear();
                return;
            }
            if matches!(self.channel, Channel::Header) {
                let Some((head, rest)) = self.buffer.split_once(MESSAGE) else {
                    return;
                };
                let head = head.trim().strip_prefix(START).unwrap_or(head).trim();
                self.channel = match head.strip_prefix("to=") {
                    Some("self") => Channel::Reasoning,
                    // llama.cpp's Glimmer parser also accepts the final message without " to=user".
                    Some("user") => Channel::Text,
                    None if head.is_empty() => Channel::Text,
                    _ if self.schema => Channel::Ignore,
                    Some("commentary") => Channel::Text,
                    None | Some("") => Channel::Ignore,
                    Some(name) => Channel::Tool {
                        name: name.to_string(),
                        body: String::new(),
                    },
                };
                self.buffer = rest.to_string();
                self.thought = false;
            }

            let marker = [END, STOP]
                .into_iter()
                .filter_map(|tag| self.buffer.find(tag).map(|index| (index, tag)))
                .min_by_key(|(index, _)| *index);
            let n = match marker {
                Some((index, _)) => index,
                None if end => self.buffer.len(),
                None => self.buffer.len() - partial_tag(&self.buffer, &[END, STOP]),
            };
            let part: String = self.buffer.drain(..n).collect();
            match &mut self.channel {
                Channel::Reasoning => self.reasoning(&part, out),
                Channel::Text => self.text(&part, out),
                Channel::Ignore => (),
                Channel::Tool { body, .. } => body.push_str(&part),
                _ => return,
            }
            if !end && marker.is_none() {
                return;
            }
            if let Channel::Tool { name, body } = std::mem::take(&mut self.channel) {
                if let Some(call) = self.atem_call(name, &body) {
                    self.calls += 1;
                    self.pending_ws.clear();
                    out.push(call);
                } else {
                    self.text(&body, out);
                }
            }
            let Some((_, tag)) = marker else { return };
            self.buffer.drain(..tag.len());
            if tag == STOP {
                self.channel = Channel::Done;
            }
        }
    }

    fn atem_call(&self, name: String, body: &str) -> Option<Piece> {
        if !self.tools.contains(&name) {
            return None;
        }
        let invoke = body
            .trim()
            .strip_prefix("<atem:function_calls>")?
            .strip_suffix("</atem:function_calls>")?
            .trim();
        let mut rest = invoke
            .strip_prefix(&format!("<atem:invoke name=\"{name}\">"))?
            .strip_suffix("</atem:invoke>")?
            .trim();
        let strings = self.string_params.get(&name);
        let mut args = Map::new();
        while !rest.is_empty() {
            let (key, value) = rest.strip_prefix("<atem:parameter name=\"")?.split_once("\">")?;
            if key.is_empty() || key.contains('"') || args.contains_key(key) {
                return None;
            }
            let (raw, tail) = value.split_once("</atem:parameter>")?;
            let arg = if strings.is_some_and(|set| set.contains(key)) {
                Json::String(raw.to_string())
            } else {
                serde_json::from_str(raw).unwrap_or_else(|_| Json::String(raw.to_string()))
            };
            args.insert(key.to_string(), arg);
            rest = tail.trim_start();
        }
        Some(Piece::Call {
            name,
            arguments: Json::Object(args).to_string(),
        })
    }
}
