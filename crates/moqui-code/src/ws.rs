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

//! The `/agentws` frame protocol (plans/agent-code/09-Wire-API.md section 2), with no transport: the host's route
//! (`crates/moqui-host/src/agentws.rs`) reads frames from the socket, hands each text frame to [`Session::on_text`]
//! and each wake of the change feed to [`Session::on_wake`], and writes the frames they return. Both run in an
//! execution context the host entered as the socket's user, one per call, as a REST call does.
//!
//! Frames (JSON text):
//!
//! | From | Frame |
//! |---|---|
//! | server | `{"hello":{environmentId, protocol, serverVersion, label, platform, capabilities, user}}`, first |
//! | client | `{"id":7,"m":"<method>","p":{..}}` request; with `"s":true` it opens a stream |
//! | server | `{"id":7,"r":{..}}` answer, `{"id":7,"e":{code, message, requiredScope, requiredPermission}}` error |
//! | server | `{"id":8,"i":{..}}` stream item, `{"id":8,"end":true}` stream end |
//! | client | `{"id":8,"cancel":true}` ends a stream |
//! | both | `{"ping":n}` and `{"pong":n}` |
//!
//! Limits kept from T3: [`MAX_STREAMS`] open streams per socket and a request frame of at most [`MAX_FRAME`] bytes.
//! Ours, which the host keeps before a frame takes a request worker: [`MAX_SOCKETS_PER_USER`] open sockets per user on
//! a node, and [`FRAMES_PER_MINUTE`] frames a minute per socket and [`USER_FRAMES_PER_MINUTE`] per user over all their
//! sockets; a frame over the rate is answered [`rate_limited`]. T3's per-device socket limit and its 8 MiB send queue
//! wait for devices (phase P6); a send that stalls closes the socket meanwhile.

// hemp: agent-code:interface/AgentSocket
use std::collections::BTreeMap;
use std::path::Path;

use moqui_core::entity::EntityFacade;
use serde_json::{json, Value};

use crate::change::Cursor;
use crate::command::{self, CommandError};
use crate::scopes::{method_spec, Grant, Refusal};
use crate::support::{has_permission, now_millis};
use crate::{environment, settings, shell, thread};

/// The most streams one socket holds open.
pub const MAX_STREAMS: usize = 64;
/// The largest request frame; uploads go over HTTP.
pub const MAX_FRAME: usize = 1024 * 1024;
/// The most changes, and about the most bytes of them, that a stream reads before it sends them; it goes on at the next wake
/// or ping.
const PASS_CHANGES: usize = 5000;
const PASS_BYTES: usize = 4 * 1024 * 1024;
/// The interval of the server's ping, in seconds.
pub const PING_SECONDS: u64 = 25;
/// A socket silent for this long is closed, in seconds.
pub const SILENT_SECONDS: u64 = 60;
/// The most sockets one user holds open on one node; the next upgrade is 429.
pub const MAX_SOCKETS_PER_USER: usize = 16;
/// The frames one socket may send a minute (a token bucket, so a burst of this many and then this rate).
pub const FRAMES_PER_MINUTE: u32 = 600;
/// The frames one user may send a minute over all their sockets on a node.
pub const USER_FRAMES_PER_MINUTE: u32 = 1200;

/// A resume with more changes than this gets a snapshot instead (plan 14 §2.2 rule 3).
pub const BACKLOG_EVENTS: usize = 2000;
/// A resume with more change bytes than this gets a snapshot instead (plan 14 §2.2 rule 3).
pub const BACKLOG_BYTES: usize = 8 * 1024 * 1024;

/// Why a stream sent a snapshot.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum SnapshotReason {
    /// The client sent no cursor.
    New,
    /// The cursor is from another feed generation (an owner move or a restore).
    Generation,
    /// The cursor is before the oldest kept change, or after the newest.
    Expired,
    /// The backlog after the cursor is over [`BACKLOG_EVENTS`] or [`BACKLOG_BYTES`].
    Backlog,
    /// A thread stream's thread changed.
    Update,
}

impl SnapshotReason {
    #[must_use]
    pub const fn name(self) -> &'static str {
        match self {
            Self::New => "new",
            Self::Generation => "generation",
            Self::Expired => "expired",
            Self::Backlog => "backlog",
            Self::Update => "update",
        }
    }
}

/// What the socket needs from the host.
pub struct Env<'a> {
    pub facade: &'a EntityFacade,
    pub runtime: &'a Path,
}

/// The protocol check of the upgrade (T3 rules): a server newer than the client does not support it; a server older
/// needs an update.
///
/// # Errors
///
/// The close reason, when the versions differ.
pub fn check_protocol(client: Option<u32>) -> Result<(), String> {
    match client {
        None => Ok(()),
        Some(version) if version == crate::PROTOCOL => Ok(()),
        Some(version) if version < crate::PROTOCOL => Err(format!(
            "client not supported: protocol {version}, this server speaks {}",
            crate::PROTOCOL
        )),
        Some(version) => Err(format!(
            "needs a newer server: the client speaks protocol {version}, this server {}",
            crate::PROTOCOL
        )),
    }
}

/// The answer to a frame over the rate: an error with the frame's id, read without building the frame's tree, so a
/// flood costs no request worker.
#[must_use]
pub fn rate_limited(text: &str) -> String {
    #[derive(serde::Deserialize)]
    struct Id {
        id: Option<u64>,
    }
    let id = serde_json::from_str::<Id>(text)
        .ok()
        .and_then(|frame| frame.id)
        .map_or(Value::Null, Value::from);
    error_frame(&id, "rate_limited", "too many frames: wait and send again")
}

/// What a `failed` error frame says; the detail is logged, not sent.
pub const FAILED_MESSAGE: &str = "the request failed on the server";

/// What `settings.updateServer` answers without a recent sign-in.
const REAUTH_MESSAGE: &str =
    "a server setting is changed after a recent sign-in: call SettingsServices.update#Settings with the user's session";

/// An error frame waiting for its request id.
type ErrorFrame = Box<dyn Fn(&Value) -> String>;

enum Stream {
    Shell {
        generation: String,
        cursor: Cursor,
    },
    /// One thread: a change for it sends the thread's snapshot again.
    Thread {
        thread_id: String,
        generation: String,
        cursor: Cursor,
    },
}

fn cursor_json(generation: &str, sequence: i64) -> Value {
    json!({"generation": generation, "sequence": sequence})
}

fn snapshot_item(id: &Value, snapshot: Value, generation: &str, reason: SnapshotReason) -> String {
    let sequence = snapshot.get("sequence").and_then(Value::as_i64).unwrap_or(0);
    json!({"id": id, "i": {
        "kind": "snapshot",
        "reason": reason.name(),
        "cursor": cursor_json(generation, sequence),
        "snapshot": snapshot,
    }})
    .to_string()
}

fn change_item(stream_id: u64, generation: &str, change: &crate::change::Change) -> String {
    json!({"id": stream_id, "i": {
        "kind": "change",
        "cursor": cursor_json(generation, change.seq),
        "change": change.to_json(),
    }})
    .to_string()
}

/// How a resume from `(generation, after)` stands against the feed: `None` resumes, else the snapshot reason.
fn resume_check(
    facade: &EntityFacade,
    current: &str,
    generation: Option<&str>,
    after: Option<i64>,
) -> Result<Option<SnapshotReason>, moqui_lib::error::Error> {
    let (Some(generation), Some(after)) = (generation, after) else {
        return Ok(Some(SnapshotReason::New));
    };
    if generation != current {
        return Ok(Some(SnapshotReason::Generation));
    }
    let latest = crate::change::latest(facade)?;
    let oldest = crate::change::oldest(facade)?;
    // a cursor after the newest change is from a lost feed; one before the oldest kept change has lost rows
    if after > latest || oldest.is_some_and(|oldest| after < oldest - 1) {
        return Ok(Some(SnapshotReason::Expired));
    }
    Ok(None)
}

/// One socket's state.
pub struct Session {
    pub user_id: String,
    pub grant: Grant,
    streams: BTreeMap<u64, Stream>,
    t3: Option<crate::t3::Connection>,
}

fn error_frame(id: &Value, code: &str, message: &str) -> String {
    json!({"id": id, "e": {"code": code, "message": message}}).to_string()
}

fn refusal_frame(id: &Value, refusal: &Refusal) -> String {
    json!({"id": id, "e": {
        "code": "forbidden",
        "message": format!("this needs scope {} and permission {}", refusal.required_scope.name(), refusal.required_permission),
        "requiredScope": refusal.required_scope.name(),
        "requiredPermission": refusal.required_permission,
    }})
    .to_string()
}

fn command_error_frame(id: &Value, err: &CommandError) -> String {
    // a refusal (invalid_command, not_found, conflict, ...) is for the client; a failure's text is for the log
    let message = if err.code == "failed" {
        tracing::warn!("agent code: a command failed: {}", err.message);
        FAILED_MESSAGE
    } else {
        err.message.as_str()
    };
    let mut e = json!({"code": err.code, "message": message});
    if let Some(permission) = err.required_permission {
        e["requiredPermission"] = json!(permission);
    }
    json!({"id": id, "e": e}).to_string()
}

/// A thread snapshot the stream may send: `None` for a deleted thread, whose content is hidden at once.
fn live_thread(snapshot: Option<Value>) -> Option<Value> {
    snapshot.filter(|s| s.get("thread").and_then(|t| t.get("status")).and_then(Value::as_str) != Some("deleted"))
}

/// A work-root answer as a reply: a refusal keeps its words, a failure goes to the log.
fn workroot_answer(
    answer: crate::workroot::Answer<Value>,
    failed: impl FnOnce(moqui_lib::error::Error) -> ErrorFrame,
) -> Result<Value, ErrorFrame> {
    match answer {
        Ok(Ok(value)) => Ok(value),
        Ok(Err(crate::workroot::Refusal::NotFound(text))) => {
            Err(Box::new(move |id| error_frame(id, "not_found", &text)))
        }
        Ok(Err(crate::workroot::Refusal::Invalid(text))) => {
            Err(Box::new(move |id| error_frame(id, "invalid_params", &text)))
        }
        Err(err) => Err(failed(err)),
    }
}

fn answer(id: &Value, result: &Value) -> String {
    json!({"id": id, "r": result}).to_string()
}

impl Session {
    #[must_use]
    pub fn new(user_id: impl Into<String>, grant: Grant) -> Self {
        Self {
            user_id: user_id.into(),
            grant,
            streams: BTreeMap::new(),
            t3: None,
        }
    }

    /// Use Effect RPC framing for the stock browser on a dedicated socket.
    #[must_use]
    pub fn browser(user_id: String, https: bool) -> Self {
        let mut session = Self::new(
            user_id,
            Grant {
                key_scopes: None,
                is_browser_session: true,
            },
        );
        session.t3 = Some(crate::t3::Connection::new(https));
        session
    }

    #[must_use]
    pub fn is_t3(&self) -> bool {
        self.t3.is_some()
    }

    /// The first frame, to a caller signed in with `AgentCodeUse`: with the exact version, the label (the host name when
    /// none is set) and the full platform, which the public descriptor leaves out.
    ///
    /// # Errors
    ///
    /// When the environment id cannot be had.
    pub fn hello(&self, env: &Env<'_>) -> Result<String, moqui_lib::error::Error> {
        Ok(json!({"hello": {
            "environmentId": environment::environment_id(env.facade, env.runtime)?,
            "protocol": crate::PROTOCOL,
            "serverVersion": environment::server_version(true),
            "label": environment::label(env.facade, true),
            "platform": environment::platform(true),
            "capabilities": environment::capabilities(),
            "user": {"userId": self.user_id},
        }})
        .to_string())
    }

    /// The open streams.
    #[must_use]
    pub fn stream_count(&self) -> usize {
        if let Some(t3) = self.t3.as_ref() {
            return t3.count();
        }
        self.streams.len()
    }

    /// The frames that answer one text frame.
    pub fn on_text(&mut self, env: &Env<'_>, text: &str) -> Vec<String> {
        if let Some(t3) = self.t3.as_mut() {
            return t3.receive(env, &self.user_id, text);
        }
        if text.len() > MAX_FRAME {
            return vec![error_frame(
                &Value::Null,
                "frame_too_large",
                "a request frame is at most 1 MiB",
            )];
        }
        let Ok(frame) = serde_json::from_str::<Value>(text) else {
            return vec![error_frame(&Value::Null, "bad_frame", "the frame is not JSON")];
        };
        if let Some(n) = frame.get("ping") {
            return vec![json!({"pong": n}).to_string()];
        }
        if frame.get("pong").is_some() {
            return Vec::new();
        }
        let id = frame.get("id").cloned().unwrap_or(Value::Null);
        let Some(stream_id) = id.as_u64() else {
            return vec![error_frame(&id, "bad_frame", "the frame needs a numeric id")];
        };
        if frame.get("cancel").and_then(Value::as_bool) == Some(true) {
            return match self.streams.remove(&stream_id) {
                Some(_) => vec![json!({"id": id, "end": true}).to_string()],
                None => Vec::new(),
            };
        }
        let Some(method) = frame.get("m").and_then(Value::as_str) else {
            return vec![error_frame(&id, "bad_frame", "the frame needs a method m")];
        };
        let Some(spec) = method_spec(method) else {
            return vec![error_frame(&id, "unknown_method", &format!("{method} is not a method"))];
        };
        if let Err(refusal) = self.grant.check(spec, has_permission) {
            return vec![refusal_frame(&id, &refusal)];
        }
        let params = frame.get("p").cloned().unwrap_or_else(|| json!({}));
        let wants_stream = frame.get("s").and_then(Value::as_bool) == Some(true);
        if spec.stream != wants_stream {
            let text = if spec.stream {
                "opens a stream: send s:true"
            } else {
                "is not a stream"
            };
            return vec![error_frame(&id, "bad_frame", &format!("{method} {text}"))];
        }
        if spec.stream {
            if self.streams.contains_key(&stream_id) {
                return vec![error_frame(&id, "bad_frame", "the stream id is open")];
            }
            if self.streams.len() >= MAX_STREAMS {
                return vec![error_frame(
                    &id,
                    "too_many_streams",
                    "a socket holds at most 64 streams",
                )];
            }
            return self.open_stream(env, stream_id, &id, method, &params);
        }
        match self.call(env, method, &params) {
            Ok(result) => vec![answer(&id, &result)],
            Err(frame) => vec![frame(&id)],
        }
    }

    pub(crate) fn call(&self, env: &Env<'_>, method: &str, params: &Value) -> Result<Value, ErrorFrame> {
        // the detail of a failure is for the log; the client is told only that it failed
        let failed = |err: moqui_lib::error::Error| -> ErrorFrame {
            tracing::warn!("agent code: {method} for {} failed: {err}", self.user_id);
            Box::new(|id| error_frame(id, "failed", FAILED_MESSAGE))
        };
        let invalid =
            |text: &'static str| -> ErrorFrame { Box::new(move |id| error_frame(id, "invalid_params", text)) };
        // a refusal the user can act on (a name or value the schema refuses) keeps its words
        let refused = |text: String| -> ErrorFrame { Box::new(move |id| error_frame(id, "invalid_params", &text)) };
        match method {
            "server.getDescriptor" => environment::descriptor(env.facade, env.runtime, true).map_err(failed),
            "server.getConfig" => Ok(json!({
                "environmentId": environment::environment_id(env.facade, env.runtime).map_err(failed)?,
                "protocol": crate::PROTOCOL,
                "serverVersion": environment::server_version(true),
                "label": environment::label(env.facade, true),
                "platform": environment::platform(true),
                "user": {"userId": self.user_id},
                "permissions": {
                    "use": has_permission(crate::USE_PERMISSION),
                    "host": has_permission(crate::HOST_PERMISSION),
                    "admin": has_permission(crate::ADMIN_PERMISSION),
                },
                "clientSettings": settings::client_settings(),
            })),
            "orchestration.dispatchCommand" => {
                let command = params.get("command").unwrap_or(params);
                command::dispatch(env.facade, &self.user_id, command, false)
                    .map(|receipt| receipt.to_json())
                    .map_err(|err| -> ErrorFrame { Box::new(move |id| command_error_frame(id, &err)) })
            }
            "orchestration.getShellSnapshot" => shell::snapshot(env.facade, &self.user_id).map_err(failed),
            "orchestration.getThreadSnapshot" => {
                let thread_id = params
                    .get("threadId")
                    .and_then(Value::as_str)
                    .ok_or_else(|| invalid("p.threadId is text"))?;
                thread::snapshot(env.facade, &self.user_id, thread_id)
                    .map_err(failed)?
                    .ok_or_else(|| -> ErrorFrame { Box::new(|id| error_frame(id, "not_found", "no such thread")) })
            }
            "orchestration.getTurnDiff" | "orchestration.getFullThreadDiff" => {
                let thread_id = params
                    .get("threadId")
                    .and_then(Value::as_str)
                    .ok_or_else(|| invalid("p.threadId is text"))?;
                let to = params
                    .get("toTurnCount")
                    .and_then(Value::as_i64)
                    .ok_or_else(|| invalid("p.toTurnCount is a number"))?;
                let from = if method == "orchestration.getTurnDiff" {
                    params.get("fromTurnCount").and_then(Value::as_i64).unwrap_or(to - 1)
                } else {
                    0
                };
                workroot_answer(
                    crate::workroot::turn_diff(env.facade, &self.user_id, thread_id, from, to),
                    failed,
                )
            }
            "projects.ensureScratch" => {
                let thread_id = params
                    .get("threadId")
                    .and_then(Value::as_str)
                    .ok_or_else(|| invalid("p.threadId is text"))?;
                let home = env.runtime.join("agent-code");
                workroot_answer(
                    crate::workroot::ensure_scratch(env.facade, &self.user_id, thread_id, &home, now_millis()),
                    failed,
                )
            }
            "review.getFilesViewed" => {
                let key = params
                    .get("reviewKey")
                    .and_then(Value::as_str)
                    .ok_or_else(|| invalid("p.reviewKey is text"))?;
                workroot_answer(crate::workroot::files_viewed(env.facade, &self.user_id, key), failed)
            }
            "review.setFilesViewed" => {
                let key = params
                    .get("reviewKey")
                    .and_then(Value::as_str)
                    .ok_or_else(|| invalid("p.reviewKey is text"))?;
                let paths: Vec<String> = params
                    .get("paths")
                    .and_then(Value::as_array)
                    .ok_or_else(|| invalid("p.paths is a list of text"))?
                    .iter()
                    .map(|path| path.as_str().map(str::to_string))
                    .collect::<Option<_>>()
                    .ok_or_else(|| invalid("p.paths is a list of text"))?;
                let viewed = params.get("viewed").and_then(Value::as_bool).unwrap_or(true);
                let head = params.get("headSha").and_then(Value::as_str);
                workroot_answer(
                    crate::workroot::set_files_viewed(
                        env.facade,
                        &self.user_id,
                        key,
                        &paths,
                        viewed,
                        head,
                        now_millis(),
                    ),
                    failed,
                )
            }
            "settings.getClient" => Ok(Value::Object(settings::client_settings())),
            "settings.updateClient" => {
                let patch = params
                    .get("patch")
                    .and_then(Value::as_object)
                    .ok_or_else(|| invalid("p.patch is an object"))?;
                settings::client_writes(patch).map_err(refused)?;
                settings::set_client(patch).map_err(failed)?;
                Ok(Value::Object(settings::client_settings()))
            }
            "settings.getServer" => Ok(Value::Object(settings::server_settings(env.facade))),
            "settings.updateServer" => {
                let patch = params
                    .get("patch")
                    .and_then(Value::as_object)
                    .ok_or_else(|| invalid("p.patch is an object"))?;
                for (name, value) in patch {
                    settings::check(settings::Kind::Server, name, value)
                        .or_else(|err| if value.is_null() { Ok(()) } else { Err(err) })
                        .map_err(|err| refused(err.0))?;
                }
                // a setting of the instance asks for a recent sign-in, which a frame has none of: a request with the user's
                // session stores it (`SettingsServices.update#Settings`)
                moqui_core::service::assert_person_confirmed()
                    .map_err(|_| -> ErrorFrame { Box::new(|id| error_frame(id, "reauth_required", REAUTH_MESSAGE)) })?;
                crate::support::in_tx(env.facade, settings::PREFERENCE, || {
                    for (name, value) in patch {
                        settings::set_server(env.facade, name, value, &self.user_id)?;
                    }
                    Ok(())
                })
                .map_err(failed)?;
                Ok(Value::Object(settings::server_settings(env.facade)))
            }
            "settings.getSchema" => Ok(settings::schema_json()),
            _ => Err(Box::new(|id| {
                error_frame(id, "unknown_method", "no handler for the method")
            })),
        }
    }

    pub(crate) fn open_stream(
        &mut self,
        env: &Env<'_>,
        stream_id: u64,
        id: &Value,
        method: &str,
        params: &Value,
    ) -> Vec<String> {
        match method {
            "orchestration.subscribeShell" => {
                let generation = match crate::change::generation(env.facade) {
                    Ok(generation) => generation,
                    Err(err) => {
                        tracing::warn!("agent code: the feed generation was not read: {err}");
                        return vec![error_frame(id, "failed", FAILED_MESSAGE)];
                    }
                };
                let asked = params.get("generation").and_then(Value::as_str);
                let after = params.get("afterSequence").and_then(Value::as_i64);
                let mut reason = match resume_check(env.facade, &generation, asked, after) {
                    Ok(reason) => reason,
                    Err(err) => {
                        tracing::warn!("agent code: the resume check of {} failed: {err}", self.user_id);
                        return vec![error_frame(id, "failed", FAILED_MESSAGE)];
                    }
                };
                if reason.is_none() {
                    let mut cursor = Cursor::after(after.unwrap_or(0));
                    match backlog(env, &self.user_id, stream_id, &generation, &mut cursor) {
                        Some(frames) => {
                            self.streams.insert(stream_id, Stream::Shell { generation, cursor });
                            return frames;
                        }
                        None => reason = Some(SnapshotReason::Backlog),
                    }
                }
                let reason = reason.unwrap_or(SnapshotReason::New);
                match self.shell_snapshot(env, stream_id, id, generation, reason) {
                    Some(frame) => {
                        let mut frames = vec![frame];
                        frames.extend(self.read_stream(env, stream_id));
                        frames
                    }
                    None => vec![error_frame(id, "failed", FAILED_MESSAGE)],
                }
            }
            "orchestration.subscribeThread" => {
                let Some(thread_id) = params.get("threadId").and_then(Value::as_str) else {
                    return vec![error_frame(id, "invalid_params", "p.threadId is text")];
                };
                let generation = match crate::change::generation(env.facade) {
                    Ok(generation) => generation,
                    Err(err) => {
                        tracing::warn!("agent code: the feed generation was not read: {err}");
                        return vec![error_frame(id, "failed", FAILED_MESSAGE)];
                    }
                };
                // a thread stream always starts with a snapshot; the cursor only names the reason
                let asked = params.get("generation").and_then(Value::as_str);
                let after = params.get("afterSequence").and_then(Value::as_i64);
                let reason = resume_check(env.facade, &generation, asked, after)
                    .ok()
                    .flatten()
                    .unwrap_or(SnapshotReason::New);
                match thread::snapshot(env.facade, &self.user_id, thread_id).map(live_thread) {
                    Ok(Some(snapshot)) => {
                        let sequence = snapshot.get("sequence").and_then(Value::as_i64).unwrap_or(0);
                        let frame = snapshot_item(id, snapshot, &generation, reason);
                        self.streams.insert(
                            stream_id,
                            Stream::Thread {
                                thread_id: thread_id.to_string(),
                                generation,
                                cursor: Cursor::after(sequence),
                            },
                        );
                        vec![frame]
                    }
                    Ok(None) => vec![error_frame(id, "not_found", "no such thread")],
                    Err(err) => {
                        tracing::warn!("agent code: the thread snapshot of {} failed: {err}", self.user_id);
                        vec![error_frame(id, "failed", FAILED_MESSAGE)]
                    }
                }
            }
            _ => vec![error_frame(id, "unknown_method", "no stream for the method")],
        }
    }

    /// Send a new shell snapshot on `stream_id` and reset its cursor. `None` when the snapshot failed.
    fn shell_snapshot(
        &mut self,
        env: &Env<'_>,
        stream_id: u64,
        id: &Value,
        generation: String,
        reason: SnapshotReason,
    ) -> Option<String> {
        match shell::snapshot(env.facade, &self.user_id) {
            Ok(snapshot) => {
                let sequence = snapshot.get("sequence").and_then(Value::as_i64).unwrap_or(0);
                let frame = snapshot_item(id, snapshot, &generation, reason);
                self.streams.insert(
                    stream_id,
                    Stream::Shell {
                        generation,
                        cursor: Cursor::after(sequence),
                    },
                );
                Some(frame)
            }
            Err(err) => {
                tracing::warn!("agent code: the shell snapshot of {} failed: {err}", self.user_id);
                None
            }
        }
    }

    fn read_stream(&mut self, env: &Env<'_>, stream_id: u64) -> Vec<String> {
        let user_id = self.user_id.clone();
        let current = crate::change::generation(env.facade).ok();
        let (moved, thread) = match self.streams.get(&stream_id) {
            None => return Vec::new(),
            Some(Stream::Shell { generation, .. }) => (current.as_ref().is_some_and(|c| c != generation), None),
            Some(Stream::Thread {
                thread_id, generation, ..
            }) => (
                current.as_ref().is_some_and(|c| c != generation),
                Some(thread_id.clone()),
            ),
        };
        if moved {
            // an owner move or a restore: the stream starts again from a snapshot
            let generation = current.unwrap_or_default();
            return match thread {
                Some(thread_id) => self.thread_again(env, stream_id, &thread_id, generation),
                None => {
                    let id = Value::from(stream_id);
                    self.shell_snapshot(env, stream_id, &id, generation, SnapshotReason::Generation)
                        .into_iter()
                        .collect()
                }
            };
        }
        match self.streams.get_mut(&stream_id) {
            Some(Stream::Thread {
                thread_id,
                generation,
                cursor,
            }) => read_thread(env, &user_id, stream_id, thread_id, generation, cursor),
            Some(Stream::Shell { generation, cursor }) => read_shell(env, &user_id, stream_id, generation, cursor),
            None => Vec::new(),
        }
    }

    fn thread_again(&mut self, env: &Env<'_>, stream_id: u64, thread_id: &str, generation: String) -> Vec<String> {
        let id = Value::from(stream_id);
        match thread::snapshot(env.facade, &self.user_id, thread_id).map(live_thread) {
            Ok(Some(snapshot)) => {
                let sequence = snapshot.get("sequence").and_then(Value::as_i64).unwrap_or(0);
                let frame = snapshot_item(&id, snapshot, &generation, SnapshotReason::Generation);
                self.streams.insert(
                    stream_id,
                    Stream::Thread {
                        thread_id: thread_id.to_string(),
                        generation,
                        cursor: Cursor::after(sequence),
                    },
                );
                vec![frame]
            }
            Ok(None) => {
                self.streams.remove(&stream_id);
                vec![json!({"id": stream_id, "end": true}).to_string()]
            }
            Err(err) => {
                tracing::warn!("agent code: the thread snapshot of {} failed: {err}", self.user_id);
                Vec::new()
            }
        }
    }

    /// The stream items after a wake (a change committed) or a ping.
    pub fn on_wake(&mut self, env: &Env<'_>) -> Vec<String> {
        if let Some(t3) = self.t3.as_mut() {
            return t3.wake(env, &self.user_id);
        }
        let ids: Vec<u64> = self.streams.keys().copied().collect();
        ids.into_iter().flat_map(|id| self.read_stream(env, id)).collect()
    }
}

/// The thread stream after a wake: one new snapshot when a change for the thread came, else nothing.
/// The changes after `cursor` as frames, or `None` when they are over [`BACKLOG_EVENTS`] or [`BACKLOG_BYTES`].
/// The cursor moves only when the frames are given.
fn backlog(env: &Env<'_>, user_id: &str, stream_id: u64, generation: &str, cursor: &mut Cursor) -> Option<Vec<String>> {
    let mut reading = cursor.clone();
    let mut frames = Vec::new();
    let mut bytes = 0usize;
    loop {
        let (changes, more) = match reading.read(env.facade, user_id) {
            Ok(read) => read,
            Err(err) => {
                tracing::warn!("agent code: the shell backlog of {user_id} was not read: {err}");
                return None;
            }
        };
        for change in changes {
            let frame = change_item(stream_id, generation, &change);
            bytes += frame.len();
            frames.push(frame);
            if frames.len() > BACKLOG_EVENTS || bytes > BACKLOG_BYTES {
                return None;
            }
        }
        if !more {
            break;
        }
    }
    *cursor = reading;
    Some(frames)
}

fn read_shell(env: &Env<'_>, user_id: &str, stream_id: u64, generation: &str, cursor: &mut Cursor) -> Vec<String> {
    let mut frames = Vec::new();
    let mut bytes = 0;
    loop {
        match cursor.read(env.facade, user_id) {
            Ok((changes, more)) => {
                for change in changes {
                    let frame = change_item(stream_id, generation, &change);
                    bytes += frame.len();
                    frames.push(frame);
                }
                if !more {
                    break;
                }
            }
            Err(err) => {
                tracing::warn!("agent code: the shell stream of {user_id} was not read: {err}");
                break;
            }
        }
        if frames.len() > PASS_CHANGES || bytes > PASS_BYTES {
            break;
        }
    }
    frames
}

fn read_thread(
    env: &Env<'_>,
    user_id: &str,
    stream_id: u64,
    thread_id: &str,
    generation: &str,
    cursor: &mut Cursor,
) -> Vec<String> {
    let mut touched = false;
    loop {
        match cursor.read(env.facade, user_id) {
            Ok((changes, more)) => {
                touched |= changes
                    .iter()
                    .any(|change| change.conversation_id.as_deref() == Some(thread_id));
                if !more {
                    break;
                }
            }
            Err(err) => {
                tracing::warn!("agent code: the thread stream of {user_id} was not read: {err}");
                return Vec::new();
            }
        }
    }
    if !touched {
        return Vec::new();
    }
    match thread::snapshot(env.facade, user_id, thread_id).map(live_thread) {
        Ok(Some(snapshot)) => {
            vec![snapshot_item(
                &Value::from(stream_id),
                snapshot,
                generation,
                SnapshotReason::Update,
            )]
        }
        Ok(None) => vec![json!({"id": stream_id, "end": true}).to_string()],
        Err(err) => {
            tracing::warn!("agent code: the thread snapshot of {user_id} failed: {err}");
            Vec::new()
        }
    }
}

#[cfg(test)]
#[path = "ws_tests.rs"]
mod tests;
