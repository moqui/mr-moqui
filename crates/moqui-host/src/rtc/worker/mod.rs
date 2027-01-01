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

//! The built-in speech worker (plans/archive/Machine-Learning.md §2.7, docs/interfaces/Call-Agent.md "The built-in
//! worker"):
//! `calls/agent@url` `local:` runs the agent bridge's worker in this process, over a pair of channels
//! ([`super::transport::pair`]) with the same messages and events as an external `ws://` worker, so the apps' agent
//! services do not change.
//!
//! One worker per agent leg ([`open`]), with three threads, none of them a media thread or the service pool's:
//!
//! - **the session** (`moqui-rtc-agent-worker`): takes `session.start` (its fields over the URL's options,
//!   [`Options`]), resolves the models ([`speech::Bound`], on the service pool), answers `session.ready` or
//!   `session.error`, then takes the bridge's 16 kHz frames and commands. Each frame goes through the level gate
//!   ([`super::voice::Gate`]): a turn starts at the first speech and is announced (`vad.start`) once it has
//!   [`super::voice::MIN_SPEECH`] of speech; it ends at a [`super::voice::PAUSE`] (`vad.end`) or at [`MAX_TURN`].
//!   Speech announced while the agent talks is barge-in: `clear` (what stops playback on the server) and `barge`, the
//!   say stopped and every say queued before it dropped. `say` goes to the speaker's queue, `clear` stops speaking
//!   the same way without `barge`, `session.end` (or the bridge going) ends the worker;
//! - **hearing** ([`hearing`], with `hear` `turns`): each announced turn streamed to speech to text about 100 ms at a
//!   time and finished at its end: `turn.final`, or `ignored` when it heard no words or failed;
//! - **speaking** ([`speaking`]): each say sentence by sentence, 24 kHz audio in 20 ms frames, `say.first_audio`,
//!   `say.visemes` from the audio's energy, `say.done` (or `say.error`).
//!
//! With `hear` `live` a live model talks with one person of the call at a time ([`talking`]), and hears as `barge` between.
//!
//! **Bounds.** A node runs at most `calls/agent@local-legs` sessions ([`Limits`]; a further one is refused `busy`).
//! The leg's principal (`startAgent`'s `userId`: the agent user, else the call's host) is checked against its quota at
//! the start (`quotaExceeded`) and before each say and turn, and each sentence and turn is kept as an `LlmCall`
//! ([`speech::FactoryMeter`]). A say waits before each sentence while more than [`MAX_AHEAD`] of its audio has not
//! played, so the bridge, which holds 60 s, never drops any and the clocks stay true. A panic in the hearing or
//! speaking thread ends the session with `session.error`. The models are those of this node's own facade (on an edge
//! node, its own bindings, not its local node's).
//!
//! Times: `start_ms` and `end_ms` are on the heard clock (the bridge's frames since the session started, 20 ms each);
//! `from_ms` and the cues' times on the worker's out clock (its frames sent, 20 ms each), which the bridge moves to the
//! leg's played clock for the room's events. The session's end cancels every engine call at its next step.

mod hearing;
mod speaking;
pub(crate) mod speech;
pub(crate) mod talking;

use std::sync::atomic::{AtomicUsize, Ordering};
use std::sync::mpsc::Sender;
use std::sync::{Arc, Mutex, OnceLock};
use std::time::{Duration, Instant};

use moqui_core::context::{ExecutionContext, ExecutionContextFactory};
use moqui_core::llm_hooks::SpeechError;
use moqui_lib::sync::lock;
use moqui_llm::provider::CancelToken;
use moqui_rtc::audio::FRAME_MS;
use serde_json::{json, Map, Value as Json};

use self::hearing::HearCmd;
use self::speaking::Say;
use self::speech::Voices;
use self::talking::Talking;
use super::agent::{message_pcm, pcm_message, IN_RATE, LEAD_BYTE, OUT_RATE, PICTURE_BYTE};
use super::transport::{self, ChannelTransport, Msg, Received, Transport};
use super::voice::{frames_ms, voiced, Gate, Step, MIN_SPEECH, PRE_ROLL_SAMPLES};

/// The URL scheme of the built-in worker.
pub(crate) const SCHEME: &str = "local:";
/// The longest turn: past it the turn ends as if paused, and the next starts if the speaker goes on.
pub(crate) const MAX_TURN: Duration = Duration::from_secs(30);
/// The audio pushed to speech to text at a time: 100 ms at 16 kHz.
const PUSH_SAMPLES: usize = IN_RATE as usize / 10;
/// A quiet this long in a turn has the stream work out its text ([`HearCmd::Partial`]), so the turn's end, a
/// [`super::voice::PAUSE`] after the speech, finds it done; the quiet after it is held back, pushed only when the
/// speaker goes on.
const FLUSH_AFTER: Duration = Duration::from_millis(200);
/// How long the session waits for `session.start`.
const START_WAIT: Duration = Duration::from_secs(10);
/// How long one wait for the bridge's next message is (the bridge sends a frame every 20 ms).
const RECV_WAIT: Duration = Duration::from_secs(1);
/// `calls/agent@local-legs` when it does not read.
const DEFAULT_LEGS: usize = 1;

/// The feature the call agent chats on (Assist in calls), whose model `auto` legs count when it shares the GPU.
const AGENT_CHAT_FEATURE: &str = "assist";
/// The most audio a say sends ahead of what has played.
pub(crate) const MAX_AHEAD: Duration = Duration::from_secs(10);
/// A frame of the worker's audio: 20 ms at 24 kHz.
pub(crate) const OUT_FRAME: usize = OUT_RATE as usize * FRAME_MS as usize / 1000;

/// What a session hears.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum Hear {
    /// Voice activity, turns and speech to text (the default).
    Turns,
    /// Voice activity for barge-in only, no speech to text (Assist in calls, §2.8).
    Barge,
    /// A live conversation with one person at a time ([`talking`]), and barge-in between them.
    Live,
}

impl Hear {
    fn name(self) -> &'static str {
        match self {
            Hear::Turns => "turns",
            Hear::Barge => "barge",
            Hear::Live => "live",
        }
    }
}

/// A session's options: the URL's (`local:?hear=barge&voice=ryan`), with `session.start`'s fields over them.
#[derive(Debug, Clone, PartialEq)]
pub(crate) struct Options {
    pub hear: Hear,
    /// An ISO 639-1 code for both directions; `None` lets the models tell.
    pub language: Option<String>,
    /// The voice says speak in; `None` is the model's default.
    pub voice: Option<String>,
    /// The speed, 1.0 the model's own.
    pub speed: Option<f32>,
}

impl Options {
    /// The options of `fields`. Err `invalid` with why, for a `hear` that is neither, rates the worker does not
    /// take, a language that is not a plain tag, a voice that is not a plain id, or a speed that is not a number from
    /// 0.25 to 4 (a string is read as one).
    pub(crate) fn read(fields: &Map<String, Json>) -> Result<Options, SpeechError> {
        let text = |name: &str| {
            fields
                .get(name)
                .and_then(Json::as_str)
                .map(str::trim)
                .filter(|value| !value.is_empty())
                .map(str::to_string)
        };
        let hear = match text("hear").as_deref() {
            None | Some("turns") => Hear::Turns,
            Some("barge") => Hear::Barge,
            Some("live") => Hear::Live,
            Some(other) => {
                return Err(SpeechError::new(
                    "invalid",
                    format!("hear is {other:?}: turns, barge or live"),
                ))
            }
        };
        for (name, rate) in [("in_rate", IN_RATE), ("out_rate", OUT_RATE)] {
            if let Some(given) = fields.get(name).filter(|given| given.as_u64() != Some(u64::from(rate))) {
                return Err(SpeechError::new(
                    "invalid",
                    format!("{name} is {given}; the built-in worker takes {rate}"),
                ));
            }
        }
        let speed = match fields.get("speed") {
            None | Some(Json::Null) => None,
            Some(Json::Number(number)) => number.as_f64().map(|speed| speed as f32),
            Some(Json::String(text)) if text.trim().is_empty() => None,
            Some(Json::String(text)) => Some(
                text.trim()
                    .parse()
                    .map_err(|_| SpeechError::new("invalid", format!("speed is {text:?}, not a number")))?,
            ),
            Some(other) => return Err(SpeechError::new("invalid", format!("speed is {other}, not a number"))),
        };
        if let Some(speed) = speed.filter(|speed| !(speed.is_finite() && (0.25..=4.0).contains(speed))) {
            return Err(SpeechError::new("invalid", format!("speed is {speed}, not 0.25 to 4")));
        }
        let language = text("language");
        if let Some(language) = language
            .as_deref()
            .filter(|language| !moqui_llm::speech::plain_language(language))
        {
            return Err(SpeechError::new(
                "invalid",
                format!("language is {language:?}, not a language tag"),
            ));
        }
        let voice = text("voice");
        if let Some(voice) = voice.as_deref().filter(|voice| !moqui_llm::speak::plain_voice(voice)) {
            return Err(SpeechError::new(
                "invalid",
                format!("voice is {voice:?}, not a voice id"),
            ));
        }
        Ok(Options {
            hear,
            language,
            voice,
            speed,
        })
    }
}

/// The options a `local:` URL gives (`local:`, `local:?hear=barge&voice=ryan`), as strings.
///
/// # Errors
///
/// `badUrl` for another scheme, or anything between `local:` and the `?`.
pub(crate) fn url_options(url: &str) -> Result<Map<String, Json>, &'static str> {
    let rest = url.trim().strip_prefix(SCHEME).ok_or("badUrl")?;
    let query = match rest.split_once('?') {
        Some(("", query)) => query,
        None if rest.is_empty() => "",
        _ => return Err("badUrl"),
    };
    let mut options = Map::new();
    for pair in query.split('&').filter(|pair| !pair.is_empty()) {
        let (name, value) = pair.split_once('=').unwrap_or((pair, ""));
        options.insert(name.to_string(), Json::String(value.to_string()));
    }
    Ok(options)
}

/// What resolves a session's models when it starts.
pub(crate) type Resolve = Box<dyn FnOnce(&Options) -> Result<Arc<dyn Voices>, SpeechError> + Send>;

/// The leg a worker serves, as `startAgent` names it.
#[derive(Debug, Clone)]
pub(crate) struct Leg {
    /// The call's room on this node, by which [`super::watch`] knows it.
    pub room: String,
    /// The call's `callSessionId`: the `LlmCall` rows' client, `call-agent:<call>`.
    pub call: String,
    /// Whom its model calls count against: the agent user, else the call's host; none for a paired node's call.
    pub user: Option<String>,
    /// Whose call it is: this server's own, or a paired node's.
    pub owner: moqui_core::edge::owner::Owner,
}

/// The bounds of a node's built-in workers.
#[derive(Debug, Clone)]
pub(crate) struct Limits {
    /// The most sessions at once (`calls/agent@local-legs`); a further one is refused `busy`.
    pub legs: usize,
    /// The sessions running, shared by the workers this bound counts (the node's, or a test's own).
    pub running: Arc<AtomicUsize>,
    /// The most audio sent ahead of what has played: a say waits before its next sentence while more is queued, so
    /// the bridge (which holds 60 s) never drops any.
    pub ahead: Duration,
}

impl Limits {
    /// The node's: `calls/agent@local-legs` (1 when it does not read), shared by every `local:` leg of the process;
    /// `auto` with the call agent's chat model on the built-in engine, `chat` (asked only for `auto`).
    pub(crate) fn of_node(property: &dyn Fn(&str) -> String, chat: &dyn Fn() -> Option<String>) -> Limits {
        static RUNNING: OnceLock<Arc<AtomicUsize>> = OnceLock::new();
        let legs = match property("calls/agent@local-legs").trim() {
            "auto" => auto_legs(chat().as_deref()),
            text => text.parse().unwrap_or(DEFAULT_LEGS),
        };
        Limits {
            legs,
            running: Arc::clone(RUNNING.get_or_init(|| Arc::new(AtomicUsize::new(0)))),
            ahead: MAX_AHEAD,
        }
    }
}

/// `calls/agent@local-legs` `auto`: what the built-in engine's helper's GPU serves (plans/archive/ML-Helper.md H-6),
/// with the agent's `chat` model when it is on that GPU; 1 on a CPU.
#[cfg(feature = "ml")]
fn auto_legs(chat: Option<&str>) -> usize {
    moqui_llm::local::engine::auto_legs(chat)
}

/// `calls/agent@local-legs` `auto` in a build without the built-in engine: the default.
#[cfg(not(feature = "ml"))]
fn auto_legs(_chat: Option<&str>) -> usize {
    DEFAULT_LEGS
}

/// The call agent's chat model on the built-in engine, its name there: Assist's (`assist`; docs/interfaces/Call-Agent.md,
/// Assist in calls) when it resolves to a local model.
fn agent_chat(factory: &Arc<ExecutionContextFactory>) -> Option<String> {
    let resolving = Arc::clone(factory);
    let model = factory.service_pools().call(move || {
        let _authz = ExecutionContext::with_current(ExecutionContext::disable_authz);
        Ok(moqui_llm::speech::local_model_of(&resolving, AGENT_CHAT_FEATURE))
    });
    model.ok().flatten()
}

/// One of a node's sessions, given back when dropped.
struct Admitted(Arc<AtomicUsize>);

impl Admitted {
    /// A place among `limits.legs`, if one is free.
    fn take(limits: &Limits) -> Option<Admitted> {
        limits
            .running
            .try_update(Ordering::SeqCst, Ordering::SeqCst, |running| {
                (running < limits.legs).then_some(running + 1)
            })
            .ok()
            .map(|_| Admitted(Arc::clone(&limits.running)))
    }
}

impl Drop for Admitted {
    fn drop(&mut self) {
        self.0.fetch_sub(1, Ordering::SeqCst);
    }
}

/// Starts the built-in worker of one agent leg for `url` (`local:...`), its models those bound in `factory`'s facade
/// and its calls counted against `leg`'s principal: the bridge's end of its channels.
///
/// # Errors
///
/// `badUrl`, or `refused` when its thread did not start.
pub(crate) fn open(
    factory: &Arc<ExecutionContextFactory>,
    url: &str,
    leg: &Leg,
) -> Result<ChannelTransport, &'static str> {
    let defaults = url_options(url)?;
    let limits = Limits::of_node(&moqui_core::context::conf_env::setting_or_property, &|| {
        agent_chat(factory)
    });
    let factory = Arc::clone(factory);
    let leg = leg.clone();
    spawn(
        defaults,
        Box::new(move |options: &Options| {
            let mut bound = speech::Bound::resolve(&factory, options.hear == Hear::Turns)?;
            if options.hear == Hear::Live {
                let talker = talking::NodeTalker {
                    factory: Arc::clone(&factory),
                    leg: leg.clone(),
                    language: options.language.clone(),
                    warming: std::sync::Mutex::default(),
                };
                talker.check()?;
                bound = bound.with_talker(Arc::new(talker));
            }
            let meter = speech::FactoryMeter {
                factory,
                user: leg.user,
                owner: leg.owner,
                client: format!("call-agent:{}", leg.call),
                write: moqui_llm::speech::record_speech_call,
            };
            Ok(Arc::new(bound.with_meter(Arc::new(meter))) as Arc<dyn Voices>)
        }),
        limits,
    )
}

/// Starts a worker with `defaults` under `session.start`'s fields, its models from `resolve`, within `limits`: the
/// bridge's end.
///
/// # Errors
///
/// `refused` when its thread did not start.
pub(crate) fn spawn(
    defaults: Map<String, Json>,
    resolve: Resolve,
    limits: Limits,
) -> Result<ChannelTransport, &'static str> {
    let (bridge, worker) = transport::pair();
    std::thread::Builder::new()
        .name("moqui-rtc-agent-worker".to_string())
        .spawn(move || session(worker, &defaults, resolve, &limits))
        .map_err(|err| {
            tracing::error!("the built-in call agent worker did not start: {err}");
            "refused"
        })?;
    Ok(bridge)
}

/// What the session, hearing and speaking threads send through, in one order: events, and audio a barge or a clear
/// makes stale. The lock makes "is this say still current" and "send its frame" one step, so no frame of a stopped say
/// follows the `clear` that stopped it.
pub(crate) struct Out {
    state: Mutex<OutState>,
}

struct OutState {
    tx: Option<Sender<Msg>>,
    /// One more at each barge or clear: a say of an older generation is stale.
    generation: u64,
    /// The audio frames sent: the out clock.
    frames: u64,
    /// When the audio sent so far has played, at the latest (sent faster than real time, it is still playing).
    talking_until: Instant,
    /// Says queued or being spoken.
    says: usize,
    /// The id of the say being spoken.
    saying: Option<Json>,
    /// The id of the last say spoken, whose audio may still be playing.
    last: Option<Json>,
}

impl Out {
    fn new(tx: Sender<Msg>) -> Out {
        Out {
            state: Mutex::new(OutState {
                tx: Some(tx),
                generation: 0,
                frames: 0,
                talking_until: Instant::now(),
                says: 0,
                saying: None,
                last: None,
            }),
        }
    }

    fn send(state: &mut OutState, msg: Msg) -> bool {
        let sent = state.tx.as_ref().is_some_and(|tx| tx.send(msg).is_ok());
        if !sent {
            state.tx = None;
        }
        sent
    }

    /// Sends an event; false once the bridge is gone.
    pub(crate) fn event(&self, event: &Json) -> bool {
        Out::send(&mut lock(&self.state), Msg::Text(event.to_string()))
    }

    /// Sends an event of a say of `generation`, unless a barge or clear has made it stale.
    pub(crate) fn say_event(&self, generation: u64, event: &Json) -> bool {
        let mut state = lock(&self.state);
        state.generation == generation && Out::send(&mut state, Msg::Text(event.to_string()))
    }

    /// Sends a 20 ms frame of a say of `generation`: its time on the out clock (ms), `None` when the say is stale or
    /// the bridge gone.
    pub(crate) fn audio(&self, generation: u64, frame: &[i16]) -> Option<u64> {
        let mut state = lock(&self.state);
        if state.generation != generation || !Out::send(&mut state, Msg::Binary(pcm_message(frame))) {
            return None;
        }
        let at = state.frames * FRAME_MS;
        state.frames += 1;
        state.talking_until = state.talking_until.max(Instant::now()) + Duration::from_millis(FRAME_MS);
        Some(at)
    }

    /// The current generation.
    pub(crate) fn generation(&self) -> u64 {
        lock(&self.state).generation
    }

    /// A say queued: its generation.
    fn queued(&self) -> u64 {
        let mut state = lock(&self.state);
        state.says += 1;
        state.generation
    }

    /// The id of the say being spoken now, or none (the one before is then the last spoken).
    pub(crate) fn saying(&self, id: Option<Json>) {
        let mut state = lock(&self.state);
        let before = std::mem::replace(&mut state.saying, id);
        if state.saying.is_none() {
            state.last = before;
        }
    }

    /// How much audio sent has not played yet (an estimate: sent faster than real time, it plays at real time).
    pub(crate) fn ahead(&self) -> Duration {
        lock(&self.state)
            .talking_until
            .saturating_duration_since(Instant::now())
    }

    /// A say done (spoken, stopped or dropped).
    pub(crate) fn done(&self) {
        let mut state = lock(&self.state);
        state.says = state.says.saturating_sub(1);
    }

    /// Whether the agent is talking: a say queued or being spoken, or its audio still playing.
    fn talking(&self) -> bool {
        let state = lock(&self.state);
        state.says > 0 || Instant::now() < state.talking_until
    }

    /// Stops the agent talking: every say so far stale, `clear` sent (the bridge drops what it holds), and for barge-in
    /// `barge` with the heard time it started and the say it cut (being spoken, or spoken and still playing: then its
    /// `say.done` came before, and the barge says its end was not heard).
    fn interrupt(&self, barge: Option<u64>) {
        let mut state = lock(&self.state);
        // the say whose audio this cuts: the one being spoken, else the last one while its audio still plays
        let playing = Instant::now() < state.talking_until;
        let cut = state.saying.clone().or_else(|| state.last.clone().filter(|_| playing));
        state.generation += 1;
        state.talking_until = Instant::now();
        Out::send(&mut state, Msg::Text(json!({"type": "clear"}).to_string()));
        if let Some(start_ms) = barge {
            let id = cut.unwrap_or(Json::Null);
            Out::send(
                &mut state,
                Msg::Text(json!({"type": "barge", "id": id, "start_ms": start_ms}).to_string()),
            );
        }
    }

    /// Lets go of the bridge: what comes after is not sent.
    fn close(&self) {
        lock(&self.state).tx = None;
    }
}

/// A turn being heard.
struct Turn {
    start_ms: u64,
    /// Announced (`vad.start`) once it had enough speech; before that it may be a click.
    announced: bool,
    /// Its audio not yet pushed, at 16 kHz in -1..1.
    pending: Vec<f32>,
    /// The quiet heard since the stream was asked for its text at a pause ([`FLUSH_AFTER`]): pushed only if the
    /// speaker goes on, so the text worked out then is the turn's.
    held: Vec<f32>,
    /// The stream was asked for its text at this pause.
    flushed: bool,
}

/// The session's hearing: the gate and the turn, on the session's thread.
struct Listener {
    gate: Gate,
    /// While the gate is closed, the last [`super::voice::PRE_ROLL`] heard, which a turn starts with (with `hear`
    /// `turns`): a soft first sound is quieter than the gate.
    lead: Vec<f32>,
    /// The frames heard: the heard clock.
    heard: u64,
    turn: Option<Turn>,
    /// The hearing thread, with `hear` `turns`.
    hearing: Option<Sender<HearCmd>>,
}

impl Listener {
    /// 20 ms that a conversation heard instead: a turn begun before is let go.
    fn pass(&mut self) {
        self.heard += 1;
        self.turn = None;
        self.gate.close();
    }

    fn heard_ms(&self) -> u64 {
        self.heard * FRAME_MS
    }

    /// The bridge's next 20 ms at 16 kHz.
    fn frame(&mut self, pcm: &[i16], out: &Out) {
        let at_ms = self.heard * FRAME_MS;
        self.heard += 1;
        match self.gate.step(voiced(pcm)) {
            Step::Silent => {
                if self.hearing.is_some() {
                    self.lead.extend(pcm.iter().map(|sample| f32::from(*sample) / 32_768.0));
                    let over = self.lead.len().saturating_sub(PRE_ROLL_SAMPLES);
                    self.lead.drain(..over);
                }
                return;
            }
            Step::Opened => {
                self.turn = Some(Turn {
                    start_ms: at_ms,
                    announced: false,
                    pending: std::mem::take(&mut self.lead),
                    held: Vec::new(),
                    flushed: false,
                });
            }
            Step::Open => {}
        }
        let Some(turn) = self.turn.as_mut() else {
            return;
        };
        if self.hearing.is_some() {
            let samples = pcm.iter().map(|sample| f32::from(*sample) / 32_768.0);
            if turn.flushed && self.gate.quiet() > 0 {
                turn.held.extend(samples);
            } else {
                if turn.flushed {
                    // the speaker went on: the quiet held back is part of the turn after all
                    turn.flushed = false;
                    turn.pending.append(&mut turn.held);
                }
                turn.pending.extend(samples);
            }
        }
        if !turn.announced && u128::from(frames_ms(self.gate.speech())) >= MIN_SPEECH.as_millis() {
            turn.announced = true;
            out.event(&json!({"type": "vad.start", "start_ms": turn.start_ms}));
            if out.talking() {
                out.interrupt(Some(turn.start_ms));
            }
            if let Some(hearing) = &self.hearing {
                let _ = hearing.send(HearCmd::Open);
            }
        }
        if turn.announced && turn.pending.len() >= PUSH_SAMPLES {
            if let Some(hearing) = &self.hearing {
                let _ = hearing.send(HearCmd::Push(std::mem::take(&mut turn.pending)));
            }
        }
        if turn.announced
            && !turn.flushed
            && !self.gate.paused()
            && u128::from(frames_ms(self.gate.quiet())) >= FLUSH_AFTER.as_millis()
        {
            turn.flushed = true;
            if let Some(hearing) = &self.hearing {
                if !turn.pending.is_empty() {
                    let _ = hearing.send(HearCmd::Push(std::mem::take(&mut turn.pending)));
                }
                let _ = hearing.send(HearCmd::Partial);
            }
        }
        if !self.gate.paused() && u128::from(frames_ms(self.gate.frames())) < MAX_TURN.as_millis() {
            return;
        }
        let pause = self.gate.close().map_or(0, |closed| closed.pause);
        let Some(mut turn) = self.turn.take() else {
            return;
        };
        if !turn.announced {
            return;
        }
        let end_ms = (at_ms + FRAME_MS).saturating_sub(frames_ms(pause));
        out.event(&json!({"type": "vad.end", "start_ms": turn.start_ms, "end_ms": end_ms}));
        if let Some(hearing) = &self.hearing {
            if !turn.pending.is_empty() {
                let _ = hearing.send(HearCmd::Push(std::mem::take(&mut turn.pending)));
            }
            let _ = hearing.send(HearCmd::Finish {
                start_ms: turn.start_ms,
                end_ms,
                at: Instant::now(),
            });
        }
    }
}

/// Waits for `session.start`: its fields, `None` when the bridge went or it did not come.
fn wait_start(worker: &mut ChannelTransport) -> Option<Map<String, Json>> {
    let until = Instant::now() + START_WAIT;
    while Instant::now() < until {
        match worker.recv_timeout(RECV_WAIT) {
            Received::Msg(Msg::Text(text)) => {
                if let Ok(Json::Object(fields)) = serde_json::from_str::<Json>(&text) {
                    if fields.get("type").and_then(Json::as_str) == Some("session.start") {
                        return Some(fields);
                    }
                }
            }
            Received::Msg(Msg::Binary(_)) | Received::Empty => {}
            Received::Closed => return None,
        }
    }
    tracing::warn!("the built-in call agent worker got no session.start");
    None
}

/// One session, on its thread: start, the frames and commands, the end.
fn session(mut worker: ChannelTransport, defaults: &Map<String, Json>, resolve: Resolve, limits: &Limits) {
    let Some(start) = wait_start(&mut worker) else {
        return;
    };
    let mut fields = defaults.clone();
    fields.extend(start);
    let refuse = |worker: &mut ChannelTransport, error: &SpeechError| {
        tracing::warn!("the built-in call agent worker refused its session: {error}");
        let _ = worker.send(Msg::Text(
            json!({"type": "session.error", "error": error.code, "message": error.message}).to_string(),
        ));
    };
    let options = match Options::read(&fields) {
        Ok(options) => options,
        Err(error) => return refuse(&mut worker, &error),
    };
    let Some(_admitted) = Admitted::take(limits) else {
        let busy = SpeechError::new(
            "busy",
            format!(
                "this node runs {} built-in agent legs at most (calls/agent@local-legs)",
                limits.legs
            ),
        );
        return refuse(&mut worker, &busy);
    };
    let voices = match resolve(&options) {
        Ok(voices) => voices,
        Err(error) => return refuse(&mut worker, &error),
    };
    if let Err(error) = voices.check_quota() {
        return refuse(&mut worker, &error);
    }
    let Some(tx) = worker.sender() else {
        return;
    };
    let out = Arc::new(Out::new(tx));
    let cancel = CancelToken::new();
    let (says, speaker) = match speaking::spawn(
        Arc::clone(&voices),
        Arc::clone(&out),
        cancel.clone(),
        &options,
        limits.ahead,
    ) {
        Ok(started) => started,
        Err(error) => return refuse(&mut worker, &error),
    };
    let (hearing, hearer) = if options.hear == Hear::Turns {
        match hearing::spawn(Arc::clone(&voices), Arc::clone(&out), cancel.clone(), &options) {
            Ok((hearing, hearer)) => (Some(hearing), Some(hearer)),
            Err(error) => {
                cancel.cancel();
                drop(says);
                let _ = speaker.join();
                return refuse(&mut worker, &error);
            }
        }
    } else {
        (None, None)
    };
    let mut talking = match (options.hear, voices.talker()) {
        (Hear::Live, Some(talker)) => Some(Talking::new(talker, Arc::clone(&out), says.clone())),
        (Hear::Live, None) => {
            cancel.cancel();
            drop(says);
            let _ = speaker.join();
            let error = SpeechError::new("notConfigured", "no model of this node talks");
            return refuse(&mut worker, &error);
        }
        _ => None,
    };
    let (hears, speaks) = voices.labels();
    out.event(&json!({"type": "session.ready", "hear": options.hear.name(), "transcribe": hears, "speak": speaks}));
    let mut listener = Listener {
        gate: Gate::default(),
        lead: Vec::new(),
        heard: 0,
        turn: None,
        hearing,
    };
    loop {
        match worker.recv_timeout(RECV_WAIT) {
            Received::Msg(Msg::Binary(bytes)) if bytes.first() == Some(&PICTURE_BYTE) => {
                if let Some(talking) = &talking {
                    talking.see(&bytes[1..]);
                }
            }
            Received::Msg(Msg::Binary(bytes)) => {
                let (pcm, lead) = (message_pcm(&bytes), bytes.first() == Some(&LEAD_BYTE));
                match &mut talking {
                    Some(talking) if talking.hear(&pcm, lead) => {
                        if !lead {
                            listener.pass();
                        }
                    }
                    _ => listener.frame(&pcm, &out),
                }
            }
            Received::Msg(Msg::Text(text)) => {
                let Ok(Json::Object(message)) = serde_json::from_str::<Json>(&text) else {
                    continue;
                };
                match message.get("type").and_then(Json::as_str).unwrap_or_default() {
                    "say" => {
                        let generation = out.queued();
                        let say = Say::of(&message, generation);
                        if says.send(say).is_err() {
                            out.done();
                        }
                    }
                    "clear" => out.interrupt(None),
                    "live.open" => {
                        if let Some(talking) = &mut talking {
                            talking.open(&message, listener.heard_ms());
                        }
                    }
                    "live.told" => {
                        if let Some(talking) = &mut talking {
                            talking.told(&message);
                        }
                    }
                    "session.end" => break,
                    other => tracing::debug!("the built-in call agent worker ignored a {other:?} message"),
                }
            }
            Received::Empty => {}
            Received::Closed => break,
        }
        if let Some(talking) = &mut talking {
            talking.turn(listener.heard_ms());
        }
    }
    drop(talking);
    // the end: every engine call stops at its next step, and nothing more goes to the bridge
    cancel.cancel();
    out.close();
    drop(says);
    drop(listener);
    let _ = speaker.join();
    if let Some(hearer) = hearer {
        let _ = hearer.join();
    }
}

#[cfg(test)]
mod tests;
