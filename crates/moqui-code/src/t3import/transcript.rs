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

//! Harness history converters (plan 21 §12 table): a Codex `rollout-*.jsonl` copy or a Claude `projects/*/*.jsonl`
//! copy becomes one portable transcript of user and assistant text. Parsing is bounded UTF-8 JSONL; a malformed or
//! oversized record is counted with its reason, never fatal. Tools, reasoning and sidechains are dropped.

use serde_json::Value as Json;

/// The most records one transcript may hold.
pub const MAX_RECORDS: usize = 100_000;
/// The most bytes one record may hold.
pub const MAX_RECORD_BYTES: usize = 4 * 1024 * 1024;
/// The most bytes of one transcript.
pub const MAX_TRANSCRIPT_BYTES: usize = 32 * 1024 * 1024;
/// The most messages kept; the first user message always stays.
pub const MAX_MESSAGES: usize = 200;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Source {
    Codex,
    Claude,
}

impl Source {
    #[must_use]
    pub fn kind(self) -> &'static str {
        match self {
            Self::Codex => "codex_session",
            Self::Claude => "claude_session",
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Message {
    pub role: &'static str,
    pub text: String,
    pub created_at: Option<String>,
}

#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub struct Malformed {
    pub not_utf8: usize,
    pub oversized: usize,
    pub not_json: usize,
}

impl Malformed {
    #[must_use]
    pub fn total(&self) -> usize {
        self.not_utf8 + self.oversized + self.not_json
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Transcript {
    pub source: Source,
    /// The native session ID a resume binds to.
    pub session_id: String,
    pub title: String,
    pub model: Option<String>,
    pub messages: Vec<Message>,
    pub malformed: Malformed,
}

/// Why a transcript was not converted.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Skip {
    TooLarge,
    TooManyRecords,
    /// No native session ID: it cannot resume and has no stable key.
    NoSessionId,
    NoUserMessage,
}

impl Skip {
    #[must_use]
    pub fn reason(&self) -> &'static str {
        match self {
            Self::TooLarge => "too_large",
            Self::TooManyRecords => "too_many_records",
            Self::NoSessionId => "no_session_id",
            Self::NoUserMessage => "no_user_message",
        }
    }
}

/// Split bytes into JSON records, counting the ones that are not UTF-8, too large or not a JSON object.
fn records(bytes: &[u8], malformed: &mut Malformed) -> Result<Vec<Json>, Skip> {
    if bytes.len() > MAX_TRANSCRIPT_BYTES {
        return Err(Skip::TooLarge);
    }
    let mut out = Vec::new();
    for (n, line) in bytes.split(|b| *b == b'\n').enumerate() {
        if n >= MAX_RECORDS {
            return Err(Skip::TooManyRecords);
        }
        if line.iter().all(u8::is_ascii_whitespace) {
            continue;
        }
        if line.len() > MAX_RECORD_BYTES {
            malformed.oversized += 1;
            continue;
        }
        let Ok(text) = std::str::from_utf8(line) else {
            malformed.not_utf8 += 1;
            continue;
        };
        match serde_json::from_str::<Json>(text) {
            Ok(value) if value.is_object() => out.push(value),
            _ => malformed.not_json += 1,
        }
    }
    Ok(out)
}

fn str_at<'a>(value: &'a Json, path: &[&str]) -> Option<&'a str> {
    let mut at = value;
    for key in path {
        at = at.get(key)?;
    }
    at.as_str().map(str::trim).filter(|s| !s.is_empty())
}

/// The visible text of a content value: a string, or the text blocks of a block list.
fn text_of(content: Option<&Json>) -> String {
    match content {
        Some(Json::String(text)) => text.trim().to_string(),
        Some(Json::Array(blocks)) => blocks
            .iter()
            .filter(|b| matches!(b["type"].as_str(), Some("text" | "input_text" | "output_text")))
            .filter_map(|b| b["text"].as_str().map(str::trim))
            .filter(|t| !t.is_empty())
            .collect::<Vec<_>>()
            .join("\n"),
        _ => String::new(),
    }
}

/// A Claude session ID must be a UUID: 8-4-4-4-12 hex digits.
#[must_use]
pub fn is_uuid(id: &str) -> bool {
    let groups: Vec<&str> = id.split('-').collect();
    groups.len() == 5
        && groups
            .iter()
            .zip([8, 4, 4, 4, 12])
            .all(|(g, n)| g.len() == n && g.bytes().all(|b| b.is_ascii_hexdigit()))
}

struct Draft {
    role: &'static str,
    text: String,
    created_at: Option<String>,
    /// A Codex `response_item` user copy, which an `event_msg` of the same prompt replaces.
    response_user: bool,
}

/// Convert one transcript. `file_stem` is the Claude fallback session ID.
///
/// # Errors
///
/// The reason the transcript is skipped.
pub fn convert(source: Source, file_stem: &str, bytes: &[u8]) -> Result<Transcript, Skip> {
    let mut malformed = Malformed::default();
    let records = records(bytes, &mut malformed)?;
    let mut session_id = match source {
        Source::Claude => file_stem.to_string(),
        Source::Codex => String::new(),
    };
    let mut title = None;
    let mut model = None;
    let mut drafts: Vec<Draft> = Vec::new();
    let canonical = match source {
        Source::Codex => canonical_response_users(&records),
        Source::Claude => std::collections::HashSet::new(),
    };
    for (index, record) in records.iter().enumerate() {
        let kind = record["type"].as_str().unwrap_or_default();
        let at = str_at(record, &["timestamp"]).map(str::to_string);
        match source {
            Source::Claude => {
                if [
                    record["isSidechain"].as_bool(),
                    record["isMeta"].as_bool(),
                    record["isCompactSummary"].as_bool(),
                ]
                .contains(&Some(true))
                {
                    continue;
                }
                if let Some(id) = str_at(record, &["sessionId"]) {
                    session_id = id.to_string();
                }
                if let Some(t) = str_at(record, &["aiTitle"]) {
                    title = Some(t.to_string());
                }
                if let Some(m) = str_at(record, &["message", "model"]).filter(|m| *m != "<synthetic>") {
                    model = Some(m.to_string());
                }
                let role = match kind {
                    "user" => "user",
                    "assistant" => "assistant",
                    _ => continue,
                };
                let text = text_of(record["message"].get("content"));
                if !text.is_empty() {
                    drafts.push(Draft {
                        role,
                        text,
                        created_at: at,
                        response_user: false,
                    });
                }
            }
            Source::Codex => match (kind, record["payload"]["type"].as_str()) {
                ("session_meta", _) => {
                    let id = str_at(record, &["payload", "id"]).or_else(|| str_at(record, &["payload", "session_id"]));
                    if session_id.is_empty() {
                        if let Some(id) = id {
                            session_id = id.to_string();
                        }
                    }
                }
                ("turn_context", _) => {
                    if let Some(m) = str_at(record, &["payload", "model"]) {
                        model = Some(m.to_string());
                    }
                }
                ("event_msg", Some("user_message")) => {
                    let text = record["payload"]["message"].as_str().unwrap_or_default();
                    if text.trim().is_empty() {
                        continue;
                    }
                    // the same prompt may come as a response copy and an event: drop the copy in this turn
                    for i in (0..drafts.len()).rev() {
                        if drafts[i].role == "assistant" {
                            break;
                        }
                        if drafts[i].response_user && drafts[i].text.trim() == text.trim() {
                            drafts.remove(i);
                            break;
                        }
                    }
                    drafts.push(Draft {
                        role: "user",
                        text: text.to_string(),
                        created_at: at,
                        response_user: false,
                    });
                }
                ("response_item", Some("message")) => {
                    let role = match record["payload"]["role"].as_str() {
                        Some("user") => "user",
                        Some("assistant") => "assistant",
                        _ => continue,
                    };
                    let text = text_of(record["payload"].get("content"));
                    if text.is_empty() || (role == "user" && canonical.contains(&index)) {
                        continue;
                    }
                    if role == "user" && event_copy_in_turn(&drafts, &text) {
                        continue;
                    }
                    drafts.push(Draft {
                        role,
                        text,
                        created_at: at,
                        response_user: role == "user",
                    });
                }
                _ => {}
            },
        }
    }
    if session_id.trim().is_empty() || (source == Source::Claude && !is_uuid(&session_id)) {
        return Err(Skip::NoSessionId);
    }
    let first = drafts
        .iter()
        .position(|d| d.role == "user")
        .ok_or(Skip::NoUserMessage)?;
    let mut kept: Vec<Message> = drafts
        .iter()
        .map(|d| Message {
            role: d.role,
            text: d.text.clone(),
            created_at: d.created_at.clone(),
        })
        .collect();
    if kept.len() > MAX_MESSAGES {
        let start = kept.len() - MAX_MESSAGES;
        if first >= start {
            kept.drain(..start);
        } else {
            let first_message = kept[first].clone();
            let tail = kept.split_off(kept.len() - (MAX_MESSAGES - 1));
            kept = std::iter::once(first_message).chain(tail).collect();
        }
    }
    let derived = drafts[first]
        .text
        .lines()
        .next()
        .unwrap_or_default()
        .chars()
        .take(100)
        .collect::<String>();
    let derived = derived.trim();
    Ok(Transcript {
        source,
        session_id,
        title: title.unwrap_or_else(|| {
            if derived.is_empty() {
                "Imported thread".into()
            } else {
                derived.into()
            }
        }),
        model,
        messages: kept,
        malformed,
    })
}

fn event_copy_in_turn(drafts: &[Draft], text: &str) -> bool {
    for d in drafts.iter().rev() {
        if d.role == "assistant" {
            return false;
        }
        if !d.response_user && d.text.trim() == text.trim() {
            return true;
        }
    }
    false
}

/// Codex response-user records whose turn ID is proven by a verbatim event copy in the same turn. Such a turn's
/// response copies may hold generated setup text, so all of them are dropped.
fn canonical_response_users(records: &[Json]) -> std::collections::HashSet<usize> {
    let mut out = std::collections::HashSet::new();
    let mut events: std::collections::HashSet<String> = std::collections::HashSet::new();
    let mut users: Vec<(usize, String, String)> = Vec::new();
    let mut finish = |events: &mut std::collections::HashSet<String>, users: &mut Vec<(usize, String, String)>| {
        let proven: std::collections::HashSet<String> = users
            .iter()
            .filter(|(_, _, text)| events.contains(text))
            .map(|(_, turn, _)| turn.clone())
            .collect();
        out.extend(
            users
                .iter()
                .filter(|(_, turn, _)| proven.contains(turn))
                .map(|(i, _, _)| *i),
        );
        events.clear();
        users.clear();
    };
    for (index, record) in records.iter().enumerate() {
        let kind = record["type"].as_str().unwrap_or_default();
        let payload = &record["payload"];
        match (kind, payload["type"].as_str(), payload["role"].as_str()) {
            ("response_item", Some("message"), Some("assistant")) => finish(&mut events, &mut users),
            ("event_msg", Some("user_message"), _) => {
                if let Some(text) = payload["message"].as_str().map(str::trim).filter(|t| !t.is_empty()) {
                    events.insert(text.to_string());
                }
            }
            ("response_item", Some("message"), Some("user")) => {
                let turn = str_at(payload, &["internal_chat_message_metadata_passthrough", "turn_id"]);
                let text = text_of(payload.get("content"));
                if let Some(turn) = turn.filter(|_| !text.is_empty()) {
                    users.push((index, turn.to_string(), text));
                }
            }
            _ => {}
        }
    }
    finish(&mut events, &mut users);
    out
}
