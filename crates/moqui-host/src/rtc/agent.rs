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

//! A voice agent in a call (docs/interfaces/Call-Agent.md): a leg whose audio comes from, and goes to, a speech worker
//! over a WebSocket (the agent bridge). `join#AgentLeg` (framework CallAgentServices) makes the agent's answered
//! `CltAgent` leg and sends `startAgent` through `send#MediaControl`; the node's `rtc-signal` handler calls [`start`],
//! which runs one thread for the leg, on the call's media node:
//!
//! - the leg is an injected source ([`super::media::add_pcm_source`]) and a consumer of the room's audio
//!   ([`super::media::attach`]), as a SIP leg is;
//! - every 20 ms the room ticks; everyone's audio but the agent's own (`minus(leg)`) is resampled to 16 kHz and sent
//!   as a binary message: one byte (leg 0) and 20 ms of PCM16 LE;
//! - the worker's binary messages (one byte, then PCM16 LE at 24 kHz, faster than real time) are resampled to 48 kHz
//!   and held here; at most [`LEAD`] frames wait in the source, so a `clear` drops at most that much that was already
//!   on its way;
//! - the worker's JSON messages go, in order, to the leg's event service (`eventService`, `events` filter) on the
//!   service pool, and the ones named in `roomEvents` go to every leg of the call as `{rtc: 'agent', leg, event}`
//!   (mouth shapes for a talking avatar, `clear`, `barge`), their times moved to the leg's played clock; a
//!   `{rtc: 'agent', leg, clock: {playedMs, queuedMs}}` frame goes out each [`CLOCK_EVERY`] while the agent speaks;
//! - the worker's `clear` drops what is held here and queued in the source (barge-in);
//! - `agentMessage` (`send#AgentLeg`) sends a JSON message to the worker (`say`, `clear`).
//!
//! The thread ends with `stopAgent` (`leave#AgentLeg`), when the room closes, or when the worker goes; then the event
//! service gets `{type: 'agent.ended', reason}` and, when the agent did not stop on its own, `leave#AgentLeg` closes
//! the leg. Nothing here runs on the media thread. The worker's URL and token are the server's settings
//! (`calls/agent@url`, `calls/agent@token` or `calls/agent@token-file`), never a request's: only a `ws://` URL, so the
//! worker is on this machine or its private network.

use std::collections::{BTreeMap, HashMap, VecDeque};
use std::io::ErrorKind;
use std::net::{TcpStream, ToSocketAddrs};
use std::sync::mpsc::{self, Receiver, RecvTimeoutError, Sender, SyncSender, TryRecvError};
use std::sync::{Arc, Mutex, OnceLock};
use std::time::{Duration, Instant};

use moqui_core::context::{ExecutionContext, ExecutionContextFactory};
use moqui_lib::object::Value;
use moqui_lib::sync::lock;
use moqui_rtc::audio::resample::Resampler;
use moqui_rtc::audio::room::AudioRoom;
use moqui_rtc::audio::{FRAME, FRAME_MS};
use serde_json::{Value as Json, json};
use tungstenite::{Message, WebSocket};

use super::Command;
use super::media::{Kinds, PcmSource};

/// The rate the room's audio goes to the worker at.
pub(crate) const IN_RATE: u32 = 16_000;
/// The rate the worker's audio comes at.
pub(crate) const OUT_RATE: u32 = 24_000;
/// The media rate.
const ROOM_RATE: u32 = 48_000;
/// The most frames that wait in the source: what a `clear` cannot take back.
pub(crate) const LEAD: u64 = 3;
/// The most audio held here (60 s); past it the oldest is dropped.
const MAX_HELD: usize = 60 * ROOM_RATE as usize;
/// A clock frame this often while the agent speaks.
pub(crate) const CLOCK_EVERY: Duration = Duration::from_millis(200);
/// The events waiting for the event service; past this one is dropped (logged).
const EVENT_QUEUE: usize = 256;
const CONSUMER_QUEUE: usize = 500;
const TICK: Duration = Duration::from_millis(FRAME_MS);
const CONNECT_TIMEOUT: Duration = Duration::from_secs(5);
const LEAVE_SERVICE: &str = "org.moqui.call.CallAgentServices.leave#AgentLeg";

/// The events the event service gets when `events` is not given.
const DEFAULT_EVENTS: &[&str] = &[
    "session.ready",
    "session.error",
    "turn.final",
    "barge",
    "ignored",
    "say.first_audio",
    "say.done",
    "say.error",
];
/// The events every leg gets when `roomEvents` is not given.
const DEFAULT_ROOM_EVENTS: &[&str] = &["say.visemes", "clear", "barge", "vad.start", "vad.end"];

/// What `startAgent` carries.
#[derive(Debug, Clone, Default)]
pub(crate) struct StartOptions {
    /// The call (its `callSessionId`), for the services.
    pub call: String,
    /// The agent's `callLegId`, its id in the room.
    pub leg: String,
    /// Called with `{callSessionId, callLegId, event}` for each event in `events`.
    pub event_service: Option<String>,
    /// More fields of the worker's `session.start` (its rates are this side's).
    pub session: serde_json::Map<String, Json>,
    pub events: Option<Vec<String>>,
    pub room_events: Option<Vec<String>>,
}

/// A command to a running agent.
enum AgentCommand {
    Send(String),
    Stop,
}

fn running() -> &'static Mutex<HashMap<String, Sender<AgentCommand>>> {
    static RUNNING: OnceLock<Mutex<HashMap<String, Sender<AgentCommand>>>> = OnceLock::new();
    RUNNING.get_or_init(|| Mutex::new(HashMap::new()))
}

fn to_room(room: &str, frame: Json) {
    if let Err(code) = super::command(Command::ToRoom {
        room: room.to_string(),
        frame,
    }) {
        tracing::debug!("call agent frame for {room} not sent: {code}");
    }
}

/// The worker's address and its `Authorization` header, from the settings.
pub(crate) fn endpoint(property: &dyn Fn(&str) -> String) -> Result<(String, Option<String>), &'static str> {
    let url = property("calls/agent@url").trim().to_string();
    if url.is_empty() {
        return Err("notConfigured");
    }
    if !url.starts_with("ws://") {
        return Err("badUrl");
    }
    let mut token = property("calls/agent@token").trim().to_string();
    if token.is_empty() {
        let file = property("calls/agent@token-file");
        let file = file.trim();
        if !file.is_empty() {
            let path = match file.strip_prefix("~/") {
                Some(rest) => std::env::var_os("HOME")
                    .map(std::path::PathBuf::from)
                    .unwrap_or_default()
                    .join(rest),
                None => std::path::PathBuf::from(file),
            };
            token = std::fs::read_to_string(path)
                .map_err(|_| "tokenUnreadable")?
                .trim()
                .to_string();
        }
    }
    Ok((
        url,
        Some(token).filter(|t| !t.is_empty()).map(|t| format!("Bearer {t}")),
    ))
}

/// Starts the agent of a leg on this node (one running for the leg already is left as it is).
pub(crate) fn start(factory: &Arc<ExecutionContextFactory>, room: &str, options: StartOptions) {
    let mut table = lock(running());
    if table.contains_key(&options.leg) {
        return;
    }
    let (commands, inbox) = mpsc::channel();
    table.insert(options.leg.clone(), commands);
    drop(table);
    let factory = Arc::clone(factory);
    let room = room.to_string();
    let leg = options.leg.clone();
    let spawned = std::thread::Builder::new()
        .name("moqui-rtc-agent".to_string())
        .spawn(move || {
            let events = EventSink::start(&factory, &room, &options);
            let reason = match Agent::open(&room, &options) {
                Ok(mut agent) => agent.run(&inbox, &room, &events),
                Err(code) => {
                    tracing::warn!("call agent of leg {} did not start: {code}", options.leg);
                    code.to_string()
                }
            };
            lock(running()).remove(&options.leg);
            events.send_last(json!({"type": "agent.ended", "reason": reason}));
            drop(events);
            if reason != "stopped" {
                super::note(
                    &factory,
                    &room,
                    LEAVE_SERVICE,
                    vec![
                        ("callLegId", Value::string(&options.leg)),
                        ("reason", Value::string(&reason)),
                    ],
                );
            }
        });
    if let Err(err) = spawned {
        tracing::error!("call agent of leg {leg} did not start, the thread did not: {err}");
        lock(running()).remove(&leg);
    }
}

/// Sends a JSON message to a leg's worker. Err `notRunning` when no agent of the leg runs here.
pub(crate) fn send(leg: &str, message: &Json) -> Result<(), &'static str> {
    let table = lock(running());
    let commands = table.get(leg).ok_or("notRunning")?;
    commands
        .send(AgentCommand::Send(message.to_string()))
        .map_err(|_| "notRunning")
}

/// Stops a leg's agent.
pub(crate) fn stop(leg: &str) {
    if let Some(commands) = lock(running()).remove(leg) {
        let _ = commands.send(AgentCommand::Stop);
    }
}

/// The events of one agent, in order, to its event service on the service pool.
struct EventSink {
    queue: Option<SyncSender<Json>>,
}

impl EventSink {
    fn start(factory: &Arc<ExecutionContextFactory>, room: &str, options: &StartOptions) -> EventSink {
        let Some(service) = options.event_service.clone().filter(|s| !s.is_empty()) else {
            return EventSink { queue: None };
        };
        let (queue, events) = mpsc::sync_channel::<Json>(EVENT_QUEUE);
        let factory = Arc::clone(factory);
        let owner = moqui_core::edge::media::room_owner(room);
        let call = options.call.clone();
        let leg = options.leg.clone();
        let spawned = std::thread::Builder::new()
            .name("moqui-rtc-agent-events".to_string())
            .spawn(move || {
                for event in events {
                    let parameters = BTreeMap::from([
                        ("callSessionId".to_string(), Value::string(&call)),
                        ("callLegId".to_string(), Value::string(&leg)),
                        ("event".to_string(), moqui_lib::json::from_json(&event)),
                    ]);
                    let service = service.clone();
                    let owner = owner.clone();
                    let done = factory.service_pools().call(move || {
                        let _authz = ExecutionContext::with_current(ExecutionContext::disable_authz);
                        moqui_core::edge::owner::with(owner, || {
                            moqui_core::service::sync(&service, &parameters).map(|_| ())
                        })
                    });
                    if let Err(err) = done {
                        tracing::warn!("call agent event of leg {leg} not handled: {}", err.message());
                    }
                }
            });
        match spawned {
            Ok(_) => EventSink { queue: Some(queue) },
            Err(err) => {
                tracing::error!("call agent events did not start: {err}");
                EventSink { queue: None }
            }
        }
    }

    fn send(&self, event: Json) {
        if let Some(queue) = &self.queue {
            if queue.try_send(event).is_err() {
                tracing::warn!("call agent event dropped: the event service is behind");
            }
        }
    }

    /// The last event (agent.ended): it waits for room in the queue, so it is never dropped.
    fn send_last(&self, event: Json) {
        if let Some(queue) = &self.queue {
            let _ = queue.send(event);
        }
    }
}

/// The agent's played clock: where the worker's audio plays on the leg.
#[derive(Debug, Default, Clone, Copy, PartialEq)]
pub(crate) struct Clock {
    /// Worker frames taken (20 ms each, the worker's out clock).
    pub received: u64,
    /// Frames pushed into the source.
    pub pushed: u64,
    /// The worker's frame `k` plays as the leg's frame `k + shift`.
    pub shift: i64,
}

impl Clock {
    /// A worker time (ms on its out clock) on the leg's played clock.
    pub(crate) fn played_ms(&self, worker_ms: f64) -> f64 {
        worker_ms + self.shift as f64 * FRAME_MS as f64
    }

    /// Everything not played was dropped; `played` frames were sent.
    pub(crate) fn cleared(&mut self, played: u64) {
        self.pushed = played;
        self.shift = i64::try_from(played).unwrap_or(i64::MAX) - i64::try_from(self.received).unwrap_or(i64::MAX);
    }
}

/// Moves the times of a room event to the leg's played clock (`from_ms` and the cues of `say.visemes`).
pub(crate) fn to_played(event: &mut Json, clock: &Clock) {
    if let Some(from) = event.get("from_ms").and_then(Json::as_f64) {
        event["from_ms"] = json!(clock.played_ms(from));
    }
    if let Some(cues) = event.get_mut("cues").and_then(Json::as_array_mut) {
        for cue in cues {
            if let Some(at) = cue.get(0).and_then(Json::as_f64) {
                cue[0] = json!(clock.played_ms(at));
            }
        }
    }
}

/// PCM16 LE bytes after one leg byte.
pub(crate) fn pcm_message(pcm: &[i16]) -> Vec<u8> {
    let mut bytes = Vec::with_capacity(1 + pcm.len() * 2);
    bytes.push(0);
    for sample in pcm {
        bytes.extend_from_slice(&sample.to_le_bytes());
    }
    bytes
}

/// The samples of a worker message (one leg byte, then PCM16 LE).
pub(crate) fn message_pcm(bytes: &[u8]) -> Vec<i16> {
    bytes
        .get(1..)
        .unwrap_or_default()
        .chunks_exact(2)
        .map(|b| i16::from_le_bytes([b[0], b[1]]))
        .collect()
}

fn names(given: Option<&Vec<String>>, default: &[&str]) -> Vec<String> {
    given
        .cloned()
        .unwrap_or_else(|| default.iter().map(|s| (*s).to_string()).collect())
}

struct Agent {
    leg: String,
    socket: WebSocket<TcpStream>,
    source: PcmSource,
    consumer: super::media::Consumer,
    room: AudioRoom,
    down: Resampler,
    up: Resampler,
    held: VecDeque<i16>,
    clock: Clock,
    events: Vec<String>,
    room_events: Vec<String>,
}

impl Agent {
    fn open(room: &str, options: &StartOptions) -> Result<Agent, &'static str> {
        let (url, authorization) = endpoint(&moqui_core::context::conf_env::setting_or_property)?;
        let uri: tungstenite::http::Uri = url.parse().map_err(|_| "badUrl")?;
        let host = uri.host().ok_or("badUrl")?;
        let port = uri.port_u16().unwrap_or(80);
        let address = (host, port)
            .to_socket_addrs()
            .map_err(|_| "unreachable")?
            .next()
            .ok_or("unreachable")?;
        let tcp = TcpStream::connect_timeout(&address, CONNECT_TIMEOUT).map_err(|_| "unreachable")?;
        tcp.set_read_timeout(Some(CONNECT_TIMEOUT)).map_err(|_| "unreachable")?;
        tcp.set_nodelay(true).map_err(|_| "unreachable")?;
        let mut request = tungstenite::ClientRequestBuilder::new(uri);
        if let Some(value) = authorization {
            request = request.with_header("Authorization", value);
        }
        let (mut socket, _) = tungstenite::client(request, tcp).map_err(|_| "refused")?;
        let mut start = options.session.clone();
        start.insert("type".to_string(), json!("session.start"));
        start.insert("in_rate".to_string(), json!(IN_RATE));
        start.insert("out_rate".to_string(), json!(OUT_RATE));
        socket
            .send(Message::Text(Json::Object(start).to_string().into()))
            .map_err(|_| "refused")?;
        socket.get_ref().set_nonblocking(true).map_err(|_| "unreachable")?;
        // the source first: it makes the room when no leg has yet
        let source = super::media::add_pcm_source(room, &options.leg)?;
        let consumer = super::media::attach(room, Kinds::Audio, CONSUMER_QUEUE)?;
        Ok(Agent {
            leg: options.leg.clone(),
            socket,
            source,
            consumer,
            room: AudioRoom::new(Default::default()),
            down: Resampler::new(ROOM_RATE, IN_RATE),
            up: Resampler::new(OUT_RATE, ROOM_RATE),
            held: VecDeque::new(),
            clock: Clock::default(),
            events: names(options.events.as_ref(), DEFAULT_EVENTS),
            room_events: names(options.room_events.as_ref(), DEFAULT_ROOM_EVENTS),
        })
    }

    /// Runs until stopped, the room closes or the worker goes: the reason.
    fn run(&mut self, inbox: &Receiver<AgentCommand>, room: &str, sink: &EventSink) -> String {
        let mut next = Instant::now() + TICK;
        let mut down = Vec::with_capacity(FRAME);
        let mut idle_ticks = 0u32;
        let mut last_clock = Instant::now();
        let mut speaking = false;
        loop {
            let wait = next.saturating_duration_since(Instant::now());
            match inbox.recv_timeout(wait) {
                Ok(AgentCommand::Stop) | Err(RecvTimeoutError::Disconnected) => {
                    let _ = self
                        .socket
                        .send(Message::Text(json!({"type": "session.end"}).to_string().into()));
                    let _ = self.socket.close(None);
                    let _ = self.socket.flush();
                    return "stopped".to_string();
                }
                Ok(AgentCommand::Send(text)) => {
                    if let Err(reason) = self.write(Message::Text(text.into())) {
                        return reason;
                    }
                    continue;
                }
                Err(RecvTimeoutError::Timeout) => {}
            }
            next += TICK;
            if next + TICK * 10 < Instant::now() {
                next = Instant::now() + TICK;
            }
            // the room's audio, less the agent's own, to the worker
            loop {
                match self.consumer.try_recv() {
                    Ok(event) => self.room.take(&event),
                    Err(TryRecvError::Empty) => break,
                    Err(TryRecvError::Disconnected) => return "roomClosed".to_string(),
                }
            }
            let mut heard = self.room.tick().minus(&self.leg).to_vec();
            heard.resize(FRAME, 0);
            down.clear();
            self.down.process(&heard, &mut down);
            if let Err(reason) = self.write(Message::Binary(pcm_message(&down).into())) {
                return reason;
            }
            // the worker's messages
            let mut took_audio = false;
            loop {
                match self.socket.read() {
                    Ok(Message::Binary(bytes)) => {
                        let mut up = Vec::with_capacity(FRAME);
                        self.up.process(&message_pcm(&bytes), &mut up);
                        self.held.extend(up);
                        while self.held.len() > MAX_HELD {
                            self.held.pop_front();
                        }
                        self.clock.received += 1;
                        took_audio = true;
                    }
                    Ok(Message::Text(text)) => {
                        let Ok(mut event) = serde_json::from_str::<Json>(text.as_str()) else {
                            continue;
                        };
                        let kind = event.get("type").and_then(Json::as_str).unwrap_or_default().to_string();
                        if kind == "clear" {
                            self.held.clear();
                            let _ = self.source.clear();
                            self.clock.cleared(self.source.played_frames());
                        }
                        if self.events.iter().any(|name| *name == kind) {
                            sink.send(event.clone());
                        }
                        if self.room_events.iter().any(|name| *name == kind) {
                            to_played(&mut event, &self.clock);
                            to_room(room, json!({"rtc": "agent", "leg": self.leg, "event": event}));
                        }
                        if kind == "session.error" {
                            return "workerRefused".to_string();
                        }
                    }
                    Ok(Message::Close(_)) => return "workerClosed".to_string(),
                    Ok(_) => {}
                    Err(tungstenite::Error::Io(err))
                        if matches!(err.kind(), ErrorKind::WouldBlock | ErrorKind::TimedOut) =>
                    {
                        break;
                    }
                    Err(_) => return "workerClosed".to_string(),
                }
            }
            // the agent's audio into the room, a few frames ahead
            idle_ticks = if took_audio { 0 } else { idle_ticks.saturating_add(1) };
            let played = self.source.played_frames();
            while self.clock.pushed < played + LEAD && !self.held.is_empty() {
                let frame: Vec<i16> = if self.held.len() >= FRAME {
                    self.held.drain(..FRAME).collect()
                } else if idle_ticks >= 2 {
                    // the end of a reply: its last part, then silence
                    let mut last: Vec<i16> = self.held.drain(..).collect();
                    last.resize(FRAME, 0);
                    self.clock.shift += 1;
                    last
                } else {
                    break;
                };
                match self.source.push(&frame) {
                    Ok(()) => self.clock.pushed += 1,
                    Err("closed") => return "roomClosed".to_string(),
                    Err(_) => {}
                }
            }
            let queued = self.clock.pushed.saturating_sub(played) + (self.held.len() / FRAME) as u64;
            let now_speaking = queued > 0;
            if now_speaking != speaking || (now_speaking && last_clock.elapsed() >= CLOCK_EVERY) {
                speaking = now_speaking;
                last_clock = Instant::now();
                to_room(
                    room,
                    json!({"rtc": "agent", "leg": self.leg, "clock": {
                        "playedMs": played * FRAME_MS, "queuedMs": queued * FRAME_MS}}),
                );
            }
            match self.socket.flush() {
                Ok(()) => {}
                Err(tungstenite::Error::Io(err)) if err.kind() == ErrorKind::WouldBlock => {}
                Err(_) => return "workerClosed".to_string(),
            }
        }
    }

    /// Writes a message; one that waits on a full socket goes with the next flush.
    fn write(&mut self, message: Message) -> Result<(), String> {
        match self.socket.write(message) {
            Ok(()) => Ok(()),
            Err(tungstenite::Error::Io(err)) if err.kind() == ErrorKind::WouldBlock => Ok(()),
            Err(_) => Err("workerClosed".to_string()),
        }
    }
}

#[cfg(test)]
#[path = "agent_tests.rs"]
mod tests;
