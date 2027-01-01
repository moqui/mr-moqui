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
//! (the agent bridge), over a WebSocket to an external worker or a pair of channels to the built-in one (`local:`,
//! [`super::worker`], plans/archive/Machine-Learning.md §2.7), both behind [`super::transport::Transport`]. `join#AgentLeg` (framework CallAgentServices) makes the agent's answered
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
//!   service pool (one the conf lists: [`takes_event_service`]), and the ones named in `roomEvents` go to every leg of
//!   the call as `{rtc: 'agent', leg, event}` (mouth shapes for a talking avatar, `clear`, `barge`), their times moved to
//!   the leg's played clock; a
//!   `{rtc: 'agent', leg, clock: {playedMs, queuedMs}}` frame goes out each [`CLOCK_EVERY`] while the agent speaks;
//! - the worker's `clear` drops what is held here and queued in the source (barge-in);
//! - `agentMessage` (`send#AgentLeg`) sends a JSON message to the worker (`say`, `clear`);
//! - a say's text is the leg's caption ([`super::captions::said`]) when its audio starts to play on the leg's played
//!   clock (its `say.first_audio` there), so the call's captions never transcribe the agent
//!   (plans/archive/Machine-Learning.md §2.8); a say cleared before it plays has none;
//! - with `hear` `live` (the built-in worker's alone; docs/ai/Assist.md, "Talking in a call") the server's `live.open` names a
//!   leg, and until the worker's `live.ended` the worker hears that leg's voice and no other, what it said just before first
//!   ([`super::leads`]). What the leg asks for (`live.ask`) goes to `hear#CallAssist`.
//!
//! The thread ends with `stopAgent` (`leave#AgentLeg`), when the room closes, or when the worker goes; then the event
//! service gets `{type: 'agent.ended', reason}` and, when the agent did not stop on its own, `leave#AgentLeg` closes
//! the leg. Nothing here runs on the media thread. The worker's URL and token are the server's settings
//! (`calls/agent@url`, `calls/agent@token` or `calls/agent@token-file`), never a request's: only a `ws://` URL, so the
//! worker is on this machine or its private network, or `local:` (with options, `local:?hear=barge`) for the built-in
//! worker in this process, which needs no token.

use std::collections::{BTreeMap, HashMap, VecDeque};
use std::sync::mpsc::{self, Receiver, RecvTimeoutError, Sender, SyncSender, TryRecvError};
use std::sync::{Arc, Mutex, OnceLock};
use std::time::{Duration, Instant};

use moqui_core::context::{ExecutionContext, ExecutionContextFactory};
use moqui_lib::object::Value;
use moqui_lib::sync::lock;
use moqui_rtc::audio::resample::Resampler;
use moqui_rtc::audio::room::AudioRoom;
use moqui_rtc::audio::{FRAME, FRAME_MS};
use moqui_rtc::LegKey;
use serde_json::{json, Value as Json};

use super::media::{Kinds, PcmSource};
use super::transport::{Msg, Received, Transport, WsTransport};
use super::Command;

/// The rate the room's audio goes to the worker at.
pub(crate) const IN_RATE: u32 = 16_000;
/// The rate the worker's audio comes at.
pub(crate) const OUT_RATE: u32 = 24_000;
/// The first byte of a message with what a leg said before its conversation began; that of all others is the leg, 0.
pub(crate) const LEAD_BYTE: u8 = 1;
/// The first byte of a message with a picture's file ([`super::watch`]).
pub(crate) const PICTURE_BYTE: u8 = 2;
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
const DEFAULT_ROOM_EVENTS: &[&str] = &[
    "say.visemes",
    "clear",
    "barge",
    "vad.start",
    "vad.end",
    "live.began",
    "live.ended",
];

/// What `startAgent` carries.
#[derive(Debug, Clone, Default)]
pub(crate) struct StartOptions {
    /// The call (its `callSessionId`), for the services.
    pub call: String,
    /// The agent's `callLegId`, its id in the room.
    pub leg: String,
    /// Called with `{callSessionId, callLegId, event}` for each event in `events`; one [`takes_event_service`] takes.
    pub event_service: Option<String>,
    /// More fields of the worker's `session.start` (its rates are this side's).
    pub session: serde_json::Map<String, Json>,
    pub events: Option<Vec<String>>,
    pub room_events: Option<Vec<String>>,
    /// Whom the built-in worker's model calls count against (the agent user, else the call's host).
    pub user: Option<String>,
}

/// A command to a running agent.
enum AgentCommand {
    Send(String),
    /// A picture's file, for the one it talks with.
    See(Vec<u8>),
    Stop,
}

/// The agents that run here, by the room and the leg: a paired node's leg ids are another database's.
type Running = HashMap<LegKey, Sender<AgentCommand>>;

fn running() -> &'static Mutex<Running> {
    static RUNNING: OnceLock<Mutex<Running>> = OnceLock::new();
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

/// The worker's address and its `Authorization` header, from the settings: a `ws://` URL, or `local:` (the built-in
/// worker, no token).
pub(crate) fn endpoint(property: &dyn Fn(&str) -> String) -> Result<(String, Option<String>), &'static str> {
    let url = property("calls/agent@url").trim().to_string();
    if url.is_empty() {
        return Err("notConfigured");
    }
    if url.starts_with(super::worker::SCHEME) {
        return Ok((url, None));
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

/// Whether the agent of a call of `room` may have `service` for its events, as a message names it and it is called as
/// internal work. For this server's own call: one of `calls/agent@event-services` or `calls/agent@services`. For a paired
/// node's call (`startAgent` came over its link): only a service this node's conf delegates, which runs on that node.
fn takes_event_service(factory: &ExecutionContextFactory, room: &str, service: &str) -> bool {
    use moqui_core::edge::owner::Owner;
    match moqui_core::edge::media::room_owner(room) {
        Owner::Paired(_) => moqui_core::edge::delegate::delegates_name(factory, service),
        Owner::Own => ["calls/agent@event-services", "calls/agent@services"]
            .iter()
            .any(|name| {
                moqui_core::context::conf_env::setting_or_property(name)
                    .split(',')
                    .any(|listed| listed.trim() == service)
            }),
    }
}

/// Starts the agent of a leg on this node (one running for the leg already is left as it is). An event service that
/// [`takes_event_service`] refuses: the agent does not start, and leaves the call.
pub(crate) fn start(factory: &Arc<ExecutionContextFactory>, room: &str, mut options: StartOptions) {
    if let Some(service) = options.event_service.as_deref() {
        if !takes_event_service(factory, room, service) {
            tracing::warn!(
                "call agent of leg {} did not start: its event service {service} is not one this node's conf lists",
                options.leg
            );
            super::note(
                factory,
                room,
                LEAVE_SERVICE,
                vec![
                    ("callLegId", Value::string(&options.leg)),
                    ("reason", Value::string("eventServiceRefused")),
                ],
            );
            return;
        }
    }
    // a paired node's user is no user here: the calls of its agent's models count against none
    if moqui_core::edge::media::room_owner(room) != moqui_core::edge::owner::Owner::Own {
        options.user = None;
    }
    let key = LegKey::new(room, &options.leg);
    let mut table = lock(running());
    if table.contains_key(&key) {
        return;
    }
    let (commands, inbox) = mpsc::channel();
    table.insert(key.clone(), commands);
    drop(table);
    let factory = Arc::clone(factory);
    let room = room.to_string();
    let started = key.clone();
    let spawned = std::thread::Builder::new()
        .name("moqui-rtc-agent".to_string())
        .spawn(move || {
            let events = EventSink::start(&factory, &room, &options);
            let reason = match Agent::open(&factory, &room, &options) {
                Ok(mut agent) => agent.run(&inbox, &room, &events),
                Err(code) => {
                    tracing::warn!("call agent of leg {} did not start: {code}", options.leg);
                    code.to_string()
                }
            };
            lock(running()).remove(&started);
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
        tracing::error!("call agent of leg {} did not start, the thread did not: {err}", key.leg);
        lock(running()).remove(&key);
    }
}

/// Whether an agent of `room`'s leg `leg` runs on this node: a voice agent's leg, which the call's captions do not
/// transcribe.
pub(crate) fn is_running(room: &str, leg: &str) -> bool {
    lock(running()).contains_key(&LegKey::new(room, leg))
}

/// Sends a JSON message to the worker of `room`'s leg `leg`. Err `notRunning` when no agent of the leg runs here.
pub(crate) fn send(room: &str, leg: &str, message: &Json) -> Result<(), &'static str> {
    let table = lock(running());
    let commands = table.get(&LegKey::new(room, leg)).ok_or("notRunning")?;
    commands
        .send(AgentCommand::Send(message.to_string()))
        .map_err(|_| "notRunning")
}

/// Shows the agent of `room`'s leg `leg` a picture's file.
pub(crate) fn see(room: &str, leg: &str, picture: Vec<u8>) -> Result<(), &'static str> {
    let table = lock(running());
    let commands = table.get(&LegKey::new(room, leg)).ok_or("notRunning")?;
    commands.send(AgentCommand::See(picture)).map_err(|_| "notRunning")
}

/// Stops the agent of `room`'s leg `leg`.
pub(crate) fn stop(room: &str, leg: &str) {
    if let Some(commands) = lock(running()).remove(&LegKey::new(room, leg)) {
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
                            // one that a paired node named runs there or not at all
                            moqui_core::edge::delegate::sync_for_owner(&service, &parameters).map(|_| ())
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
        .as_chunks::<2>()
        .0
        .iter()
        .map(|b| i16::from_le_bytes(*b))
        .collect()
}

fn names(given: Option<&Vec<String>>, default: &[&str]) -> Vec<String> {
    given
        .cloned()
        .unwrap_or_else(|| default.iter().map(|s| (*s).to_string()).collect())
}

/// Whom the worker talks with, with `hear` `live`.
#[derive(Default)]
struct Live {
    leads: super::leads::Leads,
    /// The leg it hears, and the number of the last `live.open` of it.
    ear: Option<(String, u64)>,
    opened: u64,
    /// Where what the leg asks for goes.
    asks: Option<Asks>,
}

type Asks = Box<dyn FnMut(super::captions::Said) + Send>;

struct Agent {
    leg: String,
    live: Option<Live>,
    transport: Box<dyn Transport>,
    source: PcmSource,
    consumer: super::media::Consumer,
    room: AudioRoom,
    down: Resampler,
    up: Resampler,
    held: VecDeque<i16>,
    clock: Clock,
    events: Vec<String>,
    room_events: Vec<String>,
    captions: SaidLines,
}

/// The text of the says sent to the worker, by id, and the lines whose audio has come, each waiting for the leg's
/// played clock to reach its start: then it is the leg's caption.
#[derive(Debug, Default)]
pub(crate) struct SaidLines {
    texts: HashMap<String, String>,
    /// `(the played frame the line starts at, its text)`, in order.
    waiting: VecDeque<(u64, String)>,
}

impl SaidLines {
    /// The bridge sent the worker `message`: a say's text is kept by its id.
    pub(crate) fn sent(&mut self, message: &Json) {
        if message.get("type").and_then(Json::as_str) != Some("say") {
            return;
        }
        let text = message.get("text").and_then(Json::as_str).unwrap_or_default().trim();
        if !text.is_empty() {
            self.texts.insert(say_id(message), text.to_string());
        }
    }

    /// A worker event: a say's first audio sets when its line starts; its end lets its text go.
    pub(crate) fn event(&mut self, event: &Json, clock: &Clock) {
        match event.get("type").and_then(Json::as_str).unwrap_or_default() {
            "say.first_audio" => {
                // a say of the worker's own comes with its text
                let own = || event.get("text").and_then(Json::as_str).map(str::to_string);
                if let Some(text) = self.texts.remove(&say_id(event)).or_else(own) {
                    let from = event.get("from_ms").and_then(Json::as_f64).unwrap_or(0.0);
                    let frame = (clock.played_ms(from).max(0.0) / FRAME_MS as f64) as u64;
                    self.waiting.push_back((frame, text));
                }
            }
            "say.done" | "say.error" => {
                self.texts.remove(&say_id(event));
            }
            _ => {}
        }
    }

    /// Everything not yet played was dropped (`clear`): its lines are not said.
    pub(crate) fn cleared(&mut self, played: u64) {
        self.waiting.retain(|(frame, _)| *frame <= played);
    }

    /// The lines whose start has played.
    pub(crate) fn due(&mut self, played: u64) -> Vec<String> {
        let mut due = Vec::new();
        while self.waiting.front().is_some_and(|(frame, _)| *frame <= played) {
            if let Some((_, text)) = self.waiting.pop_front() {
                due.push(text);
            }
        }
        due
    }
}

/// A say's id as text (`null` and a number too).
fn say_id(message: &Json) -> String {
    message.get("id").map(Json::to_string).unwrap_or_default()
}

impl Agent {
    /// Connects to the worker of the settings, starts its session and attaches the leg's media.
    fn open(factory: &Arc<ExecutionContextFactory>, room: &str, options: &StartOptions) -> Result<Agent, &'static str> {
        let transport = connect(
            factory,
            room,
            options,
            &moqui_core::context::conf_env::setting_or_property,
        )?;
        let mut agent = Agent::attach(room, options, transport)?;
        if let Some(live) = &mut agent.live {
            let call = options.call.clone();
            let hearer = super::captions::Hearer::start(factory, room, &call).ok_or("refused")?;
            live.asks = Some(Box::new(move |said| {
                hearer.hear(&call, said);
            }));
        }
        Ok(agent)
    }

    /// Starts the worker's session over `transport` (`session.start`, this side's rates over `options.session`) and
    /// attaches the leg's media: its source in the room and a consumer of the room's audio.
    fn attach(room: &str, options: &StartOptions, mut transport: Box<dyn Transport>) -> Result<Agent, &'static str> {
        let mut start = options.session.clone();
        start.insert("type".to_string(), json!("session.start"));
        start.insert("in_rate".to_string(), json!(IN_RATE));
        start.insert("out_rate".to_string(), json!(OUT_RATE));
        transport
            .send(Msg::Text(Json::Object(start).to_string()))
            .map_err(|_| "refused")?;
        // the source first: it makes the room when no leg has yet
        let source = super::media::add_pcm_source(room, &options.leg)?;
        let consumer = super::media::attach(room, Kinds::Audio, CONSUMER_QUEUE)?;
        Ok(Agent {
            leg: options.leg.clone(),
            live: wants_live(options).then(Live::default),
            transport,
            source,
            consumer,
            room: AudioRoom::new(Default::default()),
            down: Resampler::new(ROOM_RATE, IN_RATE),
            up: Resampler::new(OUT_RATE, ROOM_RATE),
            held: VecDeque::new(),
            clock: Clock::default(),
            events: names(options.events.as_ref(), DEFAULT_EVENTS),
            room_events: names(options.room_events.as_ref(), DEFAULT_ROOM_EVENTS),
            captions: SaidLines::default(),
        })
    }

    /// A `live.open` for the worker: it hears that leg from here on. Out: what the leg said just before; none for another
    /// message.
    fn opens(&mut self, message: &mut Json) -> Option<Vec<i16>> {
        let live = self.live.as_mut().filter(|_| message["type"] == "live.open")?;
        let leg = message["leg"].as_str().unwrap_or_default().to_string();
        live.opened += 1;
        message["n"] = json!(live.opened);
        let lead = live.leads.said(&leg);
        live.ear = Some((leg, live.opened));
        Some(lead)
    }

    /// A worker event of the live voice.
    fn talks(&mut self, room: &str, kind: &str, event: &Json) {
        let Some(live) = &mut self.live else { return };
        let text = |name: &str| event[name].as_str().unwrap_or_default().to_string();
        match kind {
            // one opened again since then goes on
            "live.ended" if live.ear.as_ref().is_some_and(|(_, n)| event["n"] == *n) => {
                live.ear = None;
                super::watch::ended(room, &self.leg);
            }
            "live.began" => super::watch::began(room, &self.leg, &text("leg")),
            "live.ask" => {
                if let Some(asks) = &mut live.asks {
                    asks(super::captions::Said {
                        leg: text("leg"),
                        text: text("text"),
                        ask: Some(text("kind")),
                    });
                }
            }
            _ => {}
        }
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
                        .transport
                        .send(Msg::Text(json!({"type": "session.end"}).to_string()));
                    let _ = self.transport.flush();
                    self.transport.close();
                    return "stopped".to_string();
                }
                Ok(AgentCommand::Send(text)) => {
                    let mut message = serde_json::from_str::<Json>(&text).unwrap_or_default();
                    self.captions.sent(&message);
                    let lead = self.opens(&mut message);
                    let text = if lead.is_some() { message.to_string() } else { text };
                    if self.transport.send(Msg::Text(text)).is_err() {
                        return "workerClosed".to_string();
                    }
                    if let Some(lead) = lead {
                        let mut bytes = pcm_message(&lead);
                        bytes[0] = LEAD_BYTE;
                        if self.transport.send(Msg::Binary(bytes)).is_err() {
                            return "workerClosed".to_string();
                        }
                    }
                    continue;
                }
                Ok(AgentCommand::See(picture)) => {
                    // the built-in worker's alone, which has conversations
                    if self.live.is_some() {
                        let bytes = std::iter::once(PICTURE_BYTE).chain(picture).collect();
                        if self.transport.send(Msg::Binary(bytes)).is_err() {
                            return "workerClosed".to_string();
                        }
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
            if let Some(live) = &mut self.live {
                live.leads.tick(&self.room, &self.leg);
                if let Some((leg, _)) = &live.ear {
                    down.fill(0);
                    if let Some(voice) = live.leads.now(leg) {
                        down.clear();
                        down.extend_from_slice(voice);
                    }
                }
            }
            if self.transport.send(Msg::Binary(pcm_message(&down))).is_err() {
                return "workerClosed".to_string();
            }
            // the worker's messages
            let mut took_audio = false;
            loop {
                match self.transport.try_recv() {
                    Received::Msg(Msg::Binary(bytes)) => {
                        let mut up = Vec::with_capacity(FRAME);
                        self.up.process(&message_pcm(&bytes), &mut up);
                        self.held.extend(up);
                        while self.held.len() > MAX_HELD {
                            self.held.pop_front();
                        }
                        self.clock.received += 1;
                        took_audio = true;
                    }
                    Received::Msg(Msg::Text(text)) => {
                        let Ok(mut event) = serde_json::from_str::<Json>(&text) else {
                            continue;
                        };
                        let kind = event.get("type").and_then(Json::as_str).unwrap_or_default().to_string();
                        if kind == "clear" {
                            self.held.clear();
                            let _ = self.source.clear();
                            self.clock.cleared(self.source.played_frames());
                            self.captions.cleared(self.source.played_frames());
                        }
                        self.captions.event(&event, &self.clock);
                        self.talks(room, &kind, &event);
                        if self.events.contains(&kind) {
                            sink.send(event.clone());
                        }
                        if self.room_events.contains(&kind) {
                            to_played(&mut event, &self.clock);
                            to_room(room, json!({"rtc": "agent", "leg": self.leg, "event": event}));
                        }
                        if kind == "session.error" {
                            return "workerRefused".to_string();
                        }
                    }
                    Received::Empty => break,
                    Received::Closed => return "workerClosed".to_string(),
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
            for line in self.captions.due(played) {
                super::captions::said(room, &self.leg, &line);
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
            if self.transport.flush().is_err() {
                return "workerClosed".to_string();
            }
        }
    }
}

/// Whether the leg's worker is to hold live conversations.
fn wants_live(options: &StartOptions) -> bool {
    options.session.get("hear").and_then(Json::as_str) == Some("live")
}

/// The transport to the worker of the settings: a WebSocket to a `ws://` worker, or the built-in worker's channels
/// for `local:`.
fn connect(
    factory: &Arc<ExecutionContextFactory>,
    room: &str,
    options: &StartOptions,
    property: &dyn Fn(&str) -> String,
) -> Result<Box<dyn Transport>, &'static str> {
    let (url, authorization) = endpoint(property)?;
    // what a live voice asks for is a director's request: from this process alone
    if wants_live(options) && !url.starts_with(super::worker::SCHEME) {
        return Err("notBuiltIn");
    }
    if url.starts_with(super::worker::SCHEME) {
        let leg = super::worker::Leg {
            room: room.to_string(),
            call: options.call.clone(),
            user: options.user.clone(),
            owner: moqui_core::edge::media::room_owner(room),
        };
        Ok(Box::new(super::worker::open(factory, &url, &leg)?))
    } else {
        Ok(Box::new(WsTransport::connect(&url, authorization)?))
    }
}

#[cfg(test)]
#[path = "agent_tests.rs"]
mod tests;
