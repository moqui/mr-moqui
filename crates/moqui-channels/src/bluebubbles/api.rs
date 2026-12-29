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

//! BlueBubbles Server's REST API v1, as the adapter calls it (its source, `packages/server/src/server/api/http/api/v1/`, at
//! v1.9.12, is the reference): the server's password as the query parameter `password` on every call (no header, no
//! token), BlueBubbles' `{status, message, data, error}` envelope, and its answers by class.

use std::io::Read as _;
use std::time::Duration;

use moqui_core::service::chat_bridge::{DeliveryOutcome, FetchedMedia};
use moqui_lib::http::{Method, OpenRequest, RestClient};
use serde_json::Value as Json;

use super::Config;

/// The most a page of messages may be: many times what the Mac's most messages a page usually are.
const PAGE_BYTES: u64 = 8 * 1024 * 1024;
/// What the client's error of an answer over its bound says.
const OVER: &str = "larger than the limit";

/// Why a call to the Mac did not answer.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum ApiError {
    /// BlueBubbles answered this status, with its error.
    Status { status: u16, message: String },
    /// The request never reached the Mac (a refused connection, an address the client refuses).
    Unreached(String),
    /// The request may have reached the Mac, and its answer was lost (a timeout).
    Lost(String),
    /// The Mac's answer is longer than one may be ([`super::ANSWER_CAP`], a page of messages [`PAGE_BYTES`]).
    TooLong,
}

impl ApiError {
    /// Whether the Mac refused the password.
    pub fn unauthorized(&self) -> bool {
        matches!(self, ApiError::Status { status: 401, .. })
    }

    /// Whether the Mac refused a call for its Private API (off, or its helper not connected).
    pub fn private_api_refused(&self) -> bool {
        matches!(self, ApiError::Status { message, .. } if message.to_ascii_lowercase().contains("private api"))
    }

    pub fn text(&self) -> String {
        match self {
            ApiError::Status { status, message } if message.is_empty() => format!("BlueBubbles answered {status}"),
            ApiError::Status { status, message } => format!("BlueBubbles answered {status}: {message}"),
            ApiError::Unreached(error) => format!("The Mac could not be reached: {error}"),
            ApiError::Lost(error) => format!("The Mac's answer was lost: {error}"),
            ApiError::TooLong => "The Mac's answer is too long".to_string(),
        }
    }

    /// A send's outcome for this failure, `what` naming what did not go. Nothing the Mac sends is deduped once sent (a
    /// `tempGuid` is refused only while it is queued), so a lost answer is uncertain.
    pub fn outcome(&self, what: &str) -> DeliveryOutcome {
        let error = format!("{what}: {}", self.text());
        match self {
            ApiError::Status { status: 401, .. } => DeliveryOutcome::Retry {
                error: format!("{}. {error}", super::REFUSED),
                not_connected: true,
            },
            ApiError::Unreached(_) => DeliveryOutcome::Retry {
                error,
                not_connected: false,
            },
            ApiError::Status { status, .. } if *status >= 500 => DeliveryOutcome::Retry {
                error,
                not_connected: false,
            },
            ApiError::Status { status: 404, .. } => DeliveryOutcome::Failed {
                reason_code: "notFound".to_string(),
                error,
            },
            ApiError::Status { .. } => DeliveryOutcome::Failed {
                reason_code: "refused".to_string(),
                error,
            },
            ApiError::Lost(_) | ApiError::TooLong => DeliveryOutcome::Uncertain { error },
        }
    }
}

/// `text` percent-encoded for a URL's path segment or query value: all but the unreserved characters.
pub fn encode(text: &str) -> String {
    let mut out = String::with_capacity(text.len());
    for byte in text.bytes() {
        if byte.is_ascii_alphanumeric() || matches!(byte, b'-' | b'.' | b'_' | b'~') {
            out.push(char::from(byte));
        } else {
            out.push_str(&format!("%{byte:02X}"));
        }
    }
    out
}

/// Whether `guid` may be a message's or an attachment's guid in a URL path.
pub fn valid_guid(guid: &str) -> bool {
    !guid.is_empty()
        && guid.len() <= 100
        && guid
            .bytes()
            .all(|b| b.is_ascii_alphanumeric() || matches!(b, b'-' | b'_' | b'.'))
}

/// The guid of a Message BlueBubbles answered.
pub fn guid_of(message: &Json) -> Option<String> {
    message
        .get("guid")
        .and_then(Json::as_str)
        .filter(|guid| valid_guid(guid))
        .map(str::to_string)
}

/// A Mac's `/server/info`, as the adapter reads it.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct ServerInfo {
    pub server_version: String,
    pub os_version: String,
    pub private_api: bool,
    pub helper_connected: bool,
    /// The Apple ID the Mac's Messages is signed in with.
    pub detected_imessage: Option<String>,
    /// How the server is reached from outside (Cloudflare, ngrok, ...).
    pub proxy_service: Option<String>,
}

/// The first three numbers of a version (`1.9.12`, `15.5`).
fn version_of(text: &str) -> (u32, u32, u32) {
    let mut numbers = text
        .trim()
        .trim_start_matches(['v', 'V'])
        .split(['.', '-', ' '])
        .map(|part| part.parse::<u32>().unwrap_or(0));
    (
        numbers.next().unwrap_or(0),
        numbers.next().unwrap_or(0),
        numbers.next().unwrap_or(0),
    )
}

impl ServerInfo {
    pub fn of(data: &Json) -> Self {
        let text = |key: &str| {
            data.get(key)
                .and_then(Json::as_str)
                .map(str::trim)
                .filter(|text| !text.is_empty())
                .map(str::to_string)
        };
        let flag = |key: &str| data.get(key).and_then(Json::as_bool).unwrap_or(false);
        Self {
            server_version: text("server_version").unwrap_or_default(),
            os_version: text("os_version").unwrap_or_default(),
            private_api: flag("private_api"),
            helper_connected: flag("helper_connected"),
            detected_imessage: text("detected_imessage"),
            proxy_service: text("proxy_service"),
        }
    }

    /// Whether the Private API is usable: on, with its helper connected (tapbacks, inline replies, typing).
    pub fn private_usable(&self) -> bool {
        self.private_api && self.helper_connected
    }

    /// Whether edits and unsend go: the Private API on macOS 13 or later.
    pub fn edits(&self) -> bool {
        self.private_usable() && version_of(&self.os_version).0 >= 13
    }

    /// Whether the server is 1.9.10 or later.
    pub fn new_enough(&self) -> bool {
        version_of(&self.server_version) >= super::MIN_SERVER
    }
}

/// BlueBubbles' error of an answer (`error.message`, else `message`), within 300 characters.
fn error_of(body: &str) -> String {
    serde_json::from_str::<Json>(body)
        .ok()
        .and_then(|answer| {
            answer
                .get("error")
                .and_then(|error| error.get("message").or_else(|| error.get("error")))
                .and_then(Json::as_str)
                .or_else(|| answer.get("message").and_then(Json::as_str))
                .map(str::to_string)
        })
        .unwrap_or_default()
        .chars()
        .take(300)
        .collect()
}

/// Calls to one bridge's Mac.
pub struct Api<'a> {
    client: &'a RestClient,
    config: &'a Config,
}

impl<'a> Api<'a> {
    pub fn new(client: &'a RestClient, config: &'a Config) -> Self {
        Self { client, config }
    }

    /// The URL of `path` (with its query) under the server's API, with the password.
    fn url(&self, path: &str) -> String {
        let base = self.config.server_url.as_deref().unwrap_or_default();
        let separator = if path.contains('?') { '&' } else { '?' };
        format!(
            "{base}/api/v1{path}{separator}password={}",
            encode(self.config.password.as_deref().unwrap_or_default())
        )
    }

    fn failure(&self, error: &moqui_lib::error::Error) -> ApiError {
        let text = self.config.scrub(&format!("{error:#}"));
        let refused =
            text.contains("internal address") || text.contains("link-local address") || text.contains("has no host");
        if refused || crate::sms::never_sent(error) {
            ApiError::Unreached(text)
        } else if text.contains(OVER) {
            ApiError::TooLong
        } else {
            ApiError::Lost(text)
        }
    }

    /// The `data` of an answer: a 2xx's; else the status and BlueBubbles' error.
    fn read(&self, status: u16, body: &str) -> Result<Json, ApiError> {
        if !(200..300).contains(&status) {
            return Err(ApiError::Status {
                status,
                message: self.config.scrub(&error_of(body)),
            });
        }
        if body.trim().is_empty() {
            return Ok(Json::Null);
        }
        let answer: Json = serde_json::from_str(body).map_err(|_| ApiError::Status {
            status: 502,
            message: "BlueBubbles' answer is not JSON".to_string(),
        })?;
        Ok(match answer {
            Json::Object(mut fields) => match fields.remove("data") {
                Some(data) => data,
                None => Json::Object(fields),
            },
            other => other,
        })
    }

    /// `GET` of `path` (with its query) under the API.
    ///
    /// # Errors
    ///
    /// As [`ApiError`].
    pub fn get(&self, path: &str) -> Result<Json, ApiError> {
        self.get_within(path, None)
    }

    fn get_within(&self, path: &str, timeout: Option<Duration>) -> Result<Json, ApiError> {
        let mut call = self
            .client
            .get(self.url(path))
            .header("Accept", "application/json")
            .max_response_bytes(super::ANSWER_CAP);
        if let Some(timeout) = timeout {
            call = call.timeout(timeout);
        }
        let response = call.send(false).map_err(|error| self.failure(&error))?;
        self.read(response.status(), response.body())
    }

    /// `POST` of JSON `body` to `path` under the API.
    ///
    /// # Errors
    ///
    /// As [`ApiError`].
    pub fn post(&self, path: &str, body: &Json) -> Result<Json, ApiError> {
        self.post_within(path, body, super::ANSWER_CAP)
    }

    /// [`Api::post`] whose answer is at most `max` bytes.
    fn post_within(&self, path: &str, body: &Json, max: u64) -> Result<Json, ApiError> {
        let response = self
            .client
            .post(self.url(path))
            .json(body)
            .max_response_bytes(max)
            .send(false)
            .map_err(|error| self.failure(&error))?;
        self.read(response.status(), response.body())
    }

    /// `DELETE` of `path` under the API.
    ///
    /// # Errors
    ///
    /// As [`ApiError`].
    pub fn delete(&self, path: &str) -> Result<Json, ApiError> {
        let response = self
            .client
            .delete(self.url(path))
            .max_response_bytes(super::ANSWER_CAP)
            .send(false)
            .map_err(|error| self.failure(&error))?;
        self.read(response.status(), response.body())
    }

    /// `/server/info`.
    ///
    /// # Errors
    ///
    /// As [`ApiError`].
    pub fn info(&self) -> Result<ServerInfo, ApiError> {
        self.get_within("/server/info", Some(Duration::from_secs(20)))
            .map(|data| ServerInfo::of(&data))
    }

    /// Message `guid`, with its chats, their people, its files and its sender; none when the Mac has no such message.
    ///
    /// # Errors
    ///
    /// As [`ApiError`].
    pub fn message(&self, guid: &str, timeout: Option<Duration>) -> Result<Option<Json>, ApiError> {
        match self.get_within(
            &format!(
                "/message/{}?with={}",
                encode(guid),
                encode("chats,chats.participants,attachment,handle")
            ),
            timeout,
        ) {
            Ok(Json::Null) => Ok(None),
            Ok(message) => Ok(Some(message)),
            Err(ApiError::Status { status: 404, .. }) => Ok(None),
            Err(error) => Err(error),
        }
    }

    /// The messages created at or after `after` (epoch milliseconds), oldest first, `limit` (at most 1,000) from
    /// `offset`, with their chats, people, files and senders. The answer is at most [`PAGE_BYTES`]: past them
    /// [`ApiError::TooLong`], and a smaller `limit` may do.
    ///
    /// # Errors
    ///
    /// As [`ApiError`].
    pub fn query(&self, after: i64, offset: usize, limit: usize) -> Result<Vec<Json>, ApiError> {
        let body = serde_json::json!({"after": after, "sort": "ASC", "offset": offset, "limit": limit.min(1000),
            "with": ["chat", "chat.participants", "attachment", "handle"]});
        match self.post_within("/message/query", &body, PAGE_BYTES)? {
            Json::Array(list) => Ok(list),
            _ => Err(ApiError::Status {
                status: 502,
                message: "BlueBubbles' message query answered no list".to_string(),
            }),
        }
    }

    /// One file as a message to chat `chat` (`POST /message/attachment`, multipart): the Message the Mac answered.
    ///
    /// # Errors
    ///
    /// As [`ApiError`].
    pub fn upload(
        &self,
        chat: &str,
        temp_guid: &str,
        file_name: &str,
        content_type: &str,
        bytes: Vec<u8>,
    ) -> Result<Json, ApiError> {
        let boundary = format!("moqui-bb-{:x}", jiff::Timestamp::now().as_nanosecond().unsigned_abs());
        let clean = |text: &str| -> String {
            text.chars()
                .filter(|c| !matches!(c, '"' | '\r' | '\n' | '\\'))
                .take(200)
                .collect()
        };
        let name = clean(file_name);
        let name = if name.trim().is_empty() {
            "file".to_string()
        } else {
            name
        };
        let mut body: Vec<u8> = Vec::with_capacity(bytes.len() + 1024);
        for (field, value) in [
            ("chatGuid", chat),
            ("tempGuid", temp_guid),
            ("name", name.as_str()),
            ("method", "apple-script"),
        ] {
            body.extend_from_slice(
                format!("--{boundary}\r\nContent-Disposition: form-data; name=\"{field}\"\r\n\r\n{value}\r\n")
                    .as_bytes(),
            );
        }
        body.extend_from_slice(
            format!(
                "--{boundary}\r\nContent-Disposition: form-data; name=\"attachment\"; filename=\"{name}\"\r\nContent-Type: {}\r\n\r\n",
                clean(content_type)
            )
            .as_bytes(),
        );
        body.extend_from_slice(&bytes);
        body.extend_from_slice(format!("\r\n--{boundary}--\r\n").as_bytes());
        let request = OpenRequest {
            method: Method::Post,
            url: self.url("/message/attachment"),
            headers: vec![(
                "Content-Type".to_string(),
                format!("multipart/form-data; boundary={boundary}"),
            )],
            body: Some(body.into()),
            timeout: Some(Duration::from_secs(90)),
        };
        let mut response = self.client.open(request).map_err(|error| self.failure(&error))?;
        let mut answer = Vec::new();
        (&mut response.reader)
            .take(1024 * 1024)
            .read_to_end(&mut answer)
            .map_err(|error| ApiError::Lost(error.to_string()))?;
        self.read(response.status, &String::from_utf8_lossy(&answer))
    }

    /// Attachment `guid`'s bytes (HEIC as JPEG, as BlueBubbles converts it), within `max` bytes.
    ///
    /// # Errors
    ///
    /// Why it was not fetched.
    pub fn download(&self, guid: &str, max: u64) -> Result<FetchedMedia, String> {
        let response = self
            .client
            .get(self.url(&format!("/attachment/{}/download", encode(guid))))
            .timeout(Duration::from_secs(60))
            .max_response_bytes(max)
            .send(false)
            .map_err(|error| {
                let text = self.config.scrub(&format!("{error:#}"));
                if text.contains(OVER) {
                    format!("the file is over {max} bytes")
                } else {
                    text
                }
            })?;
        if response.status() != 200 {
            return Err(format!("the Mac answered {} for the file", response.status()));
        }
        if u64::try_from(response.bytes().len()).unwrap_or(u64::MAX) > max {
            return Err(format!("the file is over {max} bytes"));
        }
        let content_type = response
            .response_headers()
            .iter()
            .find(|(key, _)| key.eq_ignore_ascii_case("content-type"))
            .map(|(_, value)| value.clone());
        Ok(FetchedMedia {
            bytes: response.bytes().to_vec(),
            content_type,
        })
    }

    /// The Mac's webhooks: each `(id, url)`.
    ///
    /// # Errors
    ///
    /// As [`ApiError`].
    pub fn webhooks(&self) -> Result<Vec<(String, String)>, ApiError> {
        let list = self.get("/webhook")?;
        Ok(list
            .as_array()
            .into_iter()
            .flatten()
            .filter_map(|hook| {
                let id = match hook.get("id")? {
                    Json::Number(number) => number.to_string(),
                    Json::String(text) => text.clone(),
                    _ => return None,
                };
                Some((
                    id,
                    hook.get("url").and_then(Json::as_str).unwrap_or_default().to_string(),
                ))
            })
            .collect())
    }
}
