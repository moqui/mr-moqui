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

//! Live captions of a call (plans/archive/Comms-Framework.md §6.4, W6), on the call's media node. `start#Captions` (framework
//! CallCaptionServices) checks the policy and sends `startCaptions` through `send#MediaControl`; the node's
//! `rtc-signal` handler calls [`start`], which attaches a consumer ([`super::media::attach`], audio only) and runs one
//! thread for the call. Every leg is told captions are on and which provider hears the audio
//! (`{rtc: 'captions', state: 'on', provider, local}`, the notice) before the consumer is attached; the driver keeps it
//! and sends it to each leg that joins later, a guest's too ([`super::Command::RoomNotice`]). A notice the driver does
//! not take starts no captions. The thread:
//!
//! - every frame goes into an [`AudioRoom`] and every 20 ms the room ticks;
//! - each leg's own audio ([`AudioRoom::leg_audio`]) is gated by its level ([`super::voice::SPEECH_DBOV`], the gate
//!   the built-in speech worker shares) and cut into chunks ([`Chunker`]) at a pause ([`super::voice::PAUSE`]) or at
//!   `calls/captions@chunk-seconds` (5); a chunk with less than [`super::voice::MIN_SPEECH`] of speech, and silence,
//!   makes nothing;
//! - a chunk is resampled to 16 kHz and WAV-encoded, and waits in a bounded queue (`calls/captions@queue`, 6) for one
//!   of `calls/captions@workers` (2) jobs on the service pool, each given `calls/captions@timeout-seconds` (20); the
//!   node's calls together run at most half the pool's workers ([`Permits`]), so a provider that hangs cannot take it;
//! - the results go out in the order the chunks were cut (so in each speaker's order), as `rtc` frames to every leg of
//!   the call through the driver ([`super::Command::ToRoom`]): `{rtc: 'caption', leg, participant, name, seq, text}`.
//!
//! **Assist in calls** (plans/archive/Machine-Learning.md §2.8). A voice agent's leg (`CltAgent`, [`super::agent`]) is
//! never cut into chunks: its words are known, so each `say` it plays comes here as a caption of that leg's text
//! ([`said`]), stored as the others are, when its audio starts on the leg's played clock. While Assist listens
//! (`startCaptions` with `assist`, and the notice says so), each leg's captions are joined until a chunk that ends at
//! a pause ([`super::voice::Chunk::ends`]; one cut at the longest length goes on), and what the leg said is handed to
//! `hear#CallAssist` ([`Hearing`]), which decides whether it is a director's request to their assistant. A chunk whose
//! text is empty still carries its end ([`Out::Silent`]), and so does the end with no audio the chunker gives when a
//! cut is followed by silence; a chunk that failed lets what the leg said go, as a gap does; and what a leg said ends
//! by time too, [`HEARD_FLUSH`] after its last caption when the leg has no chunk open or waiting. The calls to
//! `hear#CallAssist` run one at a time, in order, on a thread of the call's own ([`Hearer`]), so a leg's name alone is
//! decided before its next words.
//!
//! **Backpressure.** A full queue drops its oldest chunk, and that chunk's place in the order goes out as a gap
//! (`{rtc: 'caption', leg, seq, gap: true}`). **Failure.** A provider error or timeout goes out once as
//! `{rtc: 'captions', state: 'unavailable', reason, message}`; the next caption that works brings `state: 'on'` back.
//! Nothing here runs on the media thread or can make it wait: the tap drops frames when this thread is behind
//! (counted), and a provider that hangs holds a worker, never this loop. Captions stop with `stop#Captions`
//! ([`stop`]: `state: 'off'`) or when the call's room closes.
//!
//! The transcriber is a trait ([`Transcriber`]): the model bound to `transcribe-live`, else to `transcribe`
//! ([`moqui_core::llm_hooks::transcribe`]; an endpoint model or one on the built-in engine,
//! plans/archive/Machine-Learning.md §2.2). With
//! `moqui_conf__calls__captions__store=true` each caption is kept as a `CallTranscript` row (`store#CallTranscript`); by default
//! nothing is stored; so they are while the call's hosts keep a transcript of it (`startCaptions` with `keep`,
//! plans/archive/Machine-Learning.md §2.9, whose notice says who turned it on, [`notice_of`]). The service decides
//! again for each caption whether it is the transcript's (the leg allows it now) and keeps it otherwise only when this
//! node keeps every caption (`captionsStore`), so neither a missed `keep: false` nor `calls/captions@store` puts the
//! words of a leg that withdrew or has not acknowledged in a transcript. Speakers are named by
//! `get#CaptionSpeaker`. On an edge node (plans/archive/Edge-Node.md §5.4) those two
//! run on its local node (delegated), and so does transcription (`transcribe#CaptionAudio`, [`DelegatedTranscriber`]),
//! where the call's rows and the agent runtime's quota are.

use std::collections::{BTreeMap, HashMap, VecDeque};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::mpsc::{self, RecvTimeoutError};
use std::sync::{Arc, Mutex, OnceLock};
use std::time::{Duration, Instant};

use moqui_audio::wav;
use moqui_core::context::{ExecutionContext, ExecutionContextFactory};
use moqui_core::llm_hooks::{SpeechError, SpeechRequest};
use moqui_lib::object::{to_plain_string, Value};
use moqui_lib::sync::lock;
use moqui_rtc::audio::room::AudioRoom;
use moqui_rtc::audio::FRAME_MS;
use serde_json::{json, Value as Json};

use super::media::{Kinds, TapEvent};
use super::voice::{Chunk, Chunker, PAUSE, SPEECH_RATE};
use super::{Command, NoticeKind};

/// The feature whose model transcribes captions; unbound, the `transcribe` model does.
const LIVE_FEATURE: &str = "transcribe-live";
/// The frames the tap holds for this thread: 4 seconds of every leg's audio at five legs.
const TAP_QUEUE: usize = 1_000;
const TICK: Duration = Duration::from_millis(FRAME_MS);

/// The settings, from the properties (docs/Run-Deploy.md).
#[derive(Debug, Clone, PartialEq)]
pub(crate) struct Settings {
    /// The longest chunk.
    pub max_chunk: Duration,
    /// Chunks waiting for a worker; past this the oldest is dropped.
    pub queue: usize,
    /// Chunks being transcribed at once.
    pub workers: usize,
    /// How long one chunk may take.
    pub timeout: Duration,
    /// Keep each caption as a `CallTranscript`.
    pub store: bool,
    pub language: Option<String>,
}

impl Default for Settings {
    fn default() -> Self {
        Settings {
            max_chunk: Duration::from_secs(5),
            queue: 6,
            workers: 2,
            timeout: Duration::from_secs(20),
            store: false,
            language: None,
        }
    }
}

impl Settings {
    pub(crate) fn from_properties(property: &dyn Fn(&str) -> String) -> Settings {
        let base = Settings::default();
        let number = |name: &str, low: u64, high: u64, default: u64| {
            property(name)
                .trim()
                .parse::<u64>()
                .map_or(default, |value| value.clamp(low, high))
        };
        let language = property("calls/captions@language").trim().to_string();
        Settings {
            max_chunk: Duration::from_secs(number("calls/captions@chunk-seconds", 1, 30, 5)),
            queue: number("calls/captions@queue", 1, 100, base.queue as u64) as usize,
            workers: number("calls/captions@workers", 1, 16, base.workers as u64) as usize,
            timeout: Duration::from_secs(number("calls/captions@timeout-seconds", 1, 300, 20)),
            store: property("calls/captions@store").trim() == "true",
            language: (!language.is_empty()).then_some(language),
        }
    }
}

/// Speech to text of one chunk: 16 kHz mono WAV.
pub(crate) trait Transcriber: Send + Sync + 'static {
    fn transcribe(&self, wav: &[u8]) -> Result<String, SpeechError>;
}

// ---------- the queue and the order ----------

/// A chunk to transcribe: its place in the call's order (`id`), its leg and its number among that leg's chunks.
pub(crate) struct Job {
    pub id: u64,
    pub leg: Arc<str>,
    pub seq: u64,
    pub wav: Vec<u8>,
}

/// A chunk not yet out: its leg, its number, whether it ends what the speaker said, and its state.
struct Entry {
    leg: Arc<str>,
    seq: u64,
    ends: bool,
    slot: Slot,
}

enum Slot {
    Waiting,
    Running(Instant),
    Done(Result<String, SpeechError>),
    /// Dropped by backpressure: a gap.
    Dropped,
    /// The end of what the leg said, with no audio ([`Pipeline::submit_end`]).
    End,
}

/// What goes out, in order.
#[derive(Debug, Clone, PartialEq)]
pub(crate) enum Out {
    Caption {
        leg: Arc<str>,
        seq: u64,
        text: String,
        /// Its chunk ended at a pause: the end of what the speaker said.
        ends: bool,
    },
    Gap {
        leg: Arc<str>,
        seq: u64,
    },
    /// A chunk of `leg` that gives no caption: its text was empty, or it was the end with no audio that follows a chunk
    /// cut at the longest length, or (`failed`) the provider failed on it. Nothing goes to the legs; Assist's joining
    /// takes its end ([`Hearing::end`]), and a failed chunk lets what the leg said go, as a gap does.
    Silent {
        leg: Arc<str>,
        ends: bool,
        failed: bool,
    },
    /// Captions work again after being unavailable.
    Available,
    Unavailable {
        reason: &'static str,
        message: String,
    },
}

/// The chunks of a call between being cut and going out: a bounded queue of waiting chunks, the running ones with
/// their deadlines, and the results held until every earlier chunk has its own.
pub(crate) struct Pipeline {
    queue: usize,
    workers: usize,
    timeout: Duration,
    next_id: u64,
    next_seq: HashMap<Arc<str>, u64>,
    waiting: VecDeque<Job>,
    /// Every chunk not yet out, by id.
    slots: BTreeMap<u64, Entry>,
    running: usize,
    unavailable: bool,
    dropped: u64,
}

impl Pipeline {
    pub(crate) fn new(settings: &Settings) -> Self {
        Pipeline {
            queue: settings.queue.max(1),
            workers: settings.workers.max(1),
            timeout: settings.timeout,
            next_id: 1,
            next_seq: HashMap::new(),
            waiting: VecDeque::new(),
            slots: BTreeMap::new(),
            running: 0,
            unavailable: false,
            dropped: 0,
        }
    }

    /// The next number among `leg`'s captions (its chunks, or the lines an agent's leg said).
    pub(crate) fn next_seq(&mut self, leg: &Arc<str>) -> u64 {
        let next = self.next_seq.entry(leg.clone()).or_insert(1);
        let seq = *next;
        *next += 1;
        seq
    }

    /// The end of what `leg` said with no audio to transcribe ([`Chunk::end`]): it takes its place in the order, done,
    /// and goes out as [`Out::Silent`] after every earlier chunk.
    pub(crate) fn submit_end(&mut self, leg: &Arc<str>) {
        let id = self.next_id;
        self.next_id += 1;
        self.slots.insert(
            id,
            Entry {
                leg: leg.clone(),
                seq: 0,
                ends: true,
                slot: Slot::End,
            },
        );
    }

    /// Whether a chunk of `leg` waits to go out.
    pub(crate) fn holds(&self, leg: &Arc<str>) -> bool {
        self.slots.values().any(|entry| &entry.leg == leg)
    }

    /// A chunk of `leg` is cut (`ends`: at a pause): it waits for a worker. When the queue is full the oldest waiting
    /// chunk is dropped.
    pub(crate) fn submit(&mut self, leg: &Arc<str>, wav: Vec<u8>, ends: bool) -> u64 {
        let id = self.next_id;
        self.next_id += 1;
        let seq = self.next_seq(leg);
        if self.waiting.len() >= self.queue {
            if let Some(oldest) = self.waiting.pop_front() {
                self.dropped += 1;
                if let Some(entry) = self.slots.get_mut(&oldest.id) {
                    entry.slot = Slot::Dropped;
                }
            }
        }
        self.slots.insert(
            id,
            Entry {
                leg: leg.clone(),
                seq,
                ends,
                slot: Slot::Waiting,
            },
        );
        self.waiting.push_back(Job {
            id,
            leg: leg.clone(),
            seq,
            wav,
        });
        id
    }

    /// The chunks that could start now: free workers with a chunk waiting for each.
    pub(crate) fn wanted(&self) -> usize {
        self.workers.saturating_sub(self.running).min(self.waiting.len())
    }

    /// The chunks that start now, as workers are free and no more than `limit` (the node's free caption jobs,
    /// [`Outside::reserve`]); each must end by `now` plus the timeout.
    pub(crate) fn start(&mut self, now: Instant, limit: usize) -> Vec<Job> {
        let mut started = Vec::new();
        while self.running < self.workers && started.len() < limit {
            let Some(job) = self.waiting.pop_front() else { break };
            if let Some(entry) = self.slots.get_mut(&job.id) {
                entry.slot = Slot::Running(now + self.timeout);
            }
            self.running += 1;
            started.push(job);
        }
        started
    }

    /// A worker's answer. One after its chunk timed out is ignored (its worker was counted free then).
    pub(crate) fn finish(&mut self, id: u64, result: Result<String, SpeechError>) {
        if let Some(entry) = self.slots.get_mut(&id) {
            if matches!(entry.slot, Slot::Running(_)) {
                entry.slot = Slot::Done(result);
                self.running = self.running.saturating_sub(1);
            }
        }
    }

    /// Chunks past their deadline time out.
    pub(crate) fn expire(&mut self, now: Instant) {
        for entry in self.slots.values_mut() {
            if let Slot::Running(deadline) = entry.slot {
                if deadline <= now {
                    entry.slot = Slot::Done(Err(SpeechError::new("timeout", "the provider did not answer in time")));
                    self.running = self.running.saturating_sub(1);
                }
            }
        }
    }

    /// What can go out now: the results of the chunks from the first on, up to the first still waiting or running.
    pub(crate) fn drain(&mut self) -> Vec<Out> {
        let mut out = Vec::new();
        while let Some(first) = self.slots.first_entry() {
            if matches!(first.get().slot, Slot::Waiting | Slot::Running(_)) {
                break;
            }
            let Entry { leg, seq, ends, slot } = first.remove();
            match slot {
                Slot::Done(Ok(text)) => {
                    if self.unavailable {
                        self.unavailable = false;
                        out.push(Out::Available);
                    }
                    let text = text.trim().to_string();
                    if !text.is_empty() {
                        out.push(Out::Caption { leg, seq, text, ends });
                    } else if ends {
                        out.push(Out::Silent {
                            leg,
                            ends,
                            failed: false,
                        });
                    }
                }
                Slot::Done(Err(error)) => {
                    if !self.unavailable {
                        self.unavailable = true;
                        out.push(Out::Unavailable {
                            reason: error.code,
                            message: error.message,
                        });
                    }
                    out.push(Out::Silent {
                        leg,
                        ends,
                        failed: true,
                    });
                }
                Slot::Dropped => out.push(Out::Gap { leg, seq }),
                Slot::End => out.push(Out::Silent {
                    leg,
                    ends,
                    failed: false,
                }),
                Slot::Waiting | Slot::Running(_) => {}
            }
        }
        out
    }

    /// When the first running chunk times out.
    pub(crate) fn next_deadline(&self) -> Option<Instant> {
        self.slots
            .values()
            .filter_map(|entry| match entry.slot {
                Slot::Running(deadline) => Some(deadline),
                _ => None,
            })
            .min()
    }

    /// Chunks dropped by backpressure so far.
    pub(crate) fn dropped(&self) -> u64 {
        self.dropped
    }
}

// ---------- one call ----------

/// A call's captions without the threads: the room's audio, a chunker per leg and the pipeline.
pub(crate) struct Captioner {
    room: AudioRoom,
    chunkers: HashMap<Arc<str>, Chunker>,
    /// Whether each leg seen is a voice agent's, whose audio is never transcribed (its words come by [`said`]).
    agents: HashMap<Arc<str>, bool>,
    pub(crate) pipeline: Pipeline,
    max_chunk: Duration,
}

impl Captioner {
    pub(crate) fn new(settings: &Settings) -> Self {
        Captioner {
            room: AudioRoom::default(),
            chunkers: HashMap::new(),
            agents: HashMap::new(),
            pipeline: Pipeline::new(settings),
            max_chunk: settings.max_chunk,
        }
    }

    fn submit(&mut self, leg: &Arc<str>, chunk: &Chunk) {
        if chunk.samples.is_empty() {
            self.pipeline.submit_end(leg);
            return;
        }
        self.pipeline
            .submit(leg, wav::write(&chunk.samples, SPEECH_RATE), chunk.ends);
    }

    /// Whether `leg` is speaking now or has a chunk waiting to go out: what it said may yet go on.
    pub(crate) fn busy(&self, leg: &Arc<str>) -> bool {
        self.chunkers.get(leg).is_some_and(Chunker::is_open) || self.pipeline.holds(leg)
    }

    /// A frame or a leave from the tap. A leg that leaves ends its chunk.
    pub(crate) fn take(&mut self, event: &TapEvent) {
        if let TapEvent::Left(leg) = event {
            if let Some(chunk) = self.chunkers.get_mut(leg).and_then(Chunker::finish) {
                self.submit(leg, &chunk);
            }
            self.chunkers.remove(leg);
            self.agents.remove(leg);
        }
        self.room.take(event);
    }

    /// The next 20 ms of every leg: decoded, gated and chunked; a leg `agent` names (asked once a leg) is left out.
    pub(crate) fn tick(&mut self, agent: &mut dyn FnMut(&str) -> bool) {
        self.room.tick();
        let mut legs: Vec<Arc<str>> = self.room.legs().cloned().collect();
        legs.extend(
            self.chunkers
                .keys()
                .filter(|leg| !legs.contains(leg))
                .cloned()
                .collect::<Vec<_>>(),
        );
        legs.sort();
        legs.dedup();
        for leg in legs {
            if *self.agents.entry(leg.clone()).or_insert_with(|| agent(&leg)) {
                continue;
            }
            let audio = self.room.leg_audio(&leg);
            let chunker = self.chunkers.entry(leg.clone()).or_insert_with(Chunker::new);
            let chunk = chunker.push(audio, self.max_chunk);
            if audio.is_none() && chunker.is_idle() {
                self.chunkers.remove(&leg);
            }
            if let Some(chunk) = chunk {
                self.submit(&leg, &chunk);
            }
        }
    }

    /// A leg's next 20 ms straight to its chunker (the tests' way in, past the decoder).
    #[cfg(test)]
    pub(crate) fn feed(&mut self, leg: &Arc<str>, pcm: Option<&[i16]>) {
        let chunker = self.chunkers.entry(leg.clone()).or_insert_with(Chunker::new);
        if let Some(chunk) = chunker.push(pcm, self.max_chunk) {
            self.submit(leg, &chunk);
        }
    }
}

// ---------- what a leg said, for Assist ----------

/// The most of one leg's speech joined while it has not paused: about two minutes of talk. Past it the leg's text is
/// let go (a request starts with the name, so a long talk with no pause is no request).
const MAX_HEARD_CHARS: usize = 2_000;
/// What a leg said ends by time this long after its last caption when the leg has no chunk open or waiting: the
/// pause, and a margin. The chunker's end after a cut ([`Chunk::end`]) comes first; this is for an end lost.
pub(crate) const HEARD_FLUSH: Duration = PAUSE.saturating_add(Duration::from_secs(1));

/// Each leg's captions joined until one ends at a pause: what the leg said, for Assist in calls (§2.8). Captions cut a
/// chunk at the longest length even mid-sentence, so a request is the chunks up to the pause that ends it.
#[derive(Default)]
pub(crate) struct Hearing {
    /// What each leg said so far, and when its last caption came.
    legs: HashMap<Arc<str>, (String, Instant)>,
}

impl Hearing {
    /// A caption of `leg` at `now`: what it said, joined, when this caption ends it.
    pub(crate) fn caption(&mut self, leg: &Arc<str>, text: &str, ends: bool, now: Instant) -> Option<String> {
        let (joined, at) = self.legs.entry(leg.clone()).or_insert_with(|| (String::new(), now));
        *at = now;
        if !joined.is_empty() {
            joined.push(' ');
        }
        joined.push_str(text.trim());
        if joined.chars().count() > MAX_HEARD_CHARS {
            self.legs.remove(leg);
            return None;
        }
        if !ends {
            return None;
        }
        self.end(leg)
    }

    /// `leg` ended what it said with no text of its own (an empty caption, the end after a cut): what it said, joined.
    pub(crate) fn end(&mut self, leg: &Arc<str>) -> Option<String> {
        self.legs
            .remove(leg)
            .map(|(said, _)| said)
            .filter(|said| !said.is_empty())
    }

    /// What legs said whose last caption is [`HEARD_FLUSH`] old at `now` and that are not `busy` (speaking, or with a
    /// chunk waiting): ended by time, in leg order.
    pub(crate) fn due(&mut self, now: Instant, busy: &dyn Fn(&Arc<str>) -> bool) -> Vec<(Arc<str>, String)> {
        let mut due: Vec<Arc<str>> = self
            .legs
            .iter()
            .filter(|(leg, (_, at))| now.saturating_duration_since(*at) >= HEARD_FLUSH && !busy(leg))
            .map(|(leg, _)| leg.clone())
            .collect();
        due.sort();
        due.into_iter()
            .filter_map(|leg| self.end(&leg).map(|said| (leg, said)))
            .collect()
    }

    /// A chunk of `leg` was dropped (a gap): what it said so far is not whole, so it is let go.
    pub(crate) fn gap(&mut self, leg: &Arc<str>) {
        self.legs.remove(leg);
    }

    /// Nobody listens: everything joined is let go.
    pub(crate) fn clear(&mut self) {
        self.legs.clear();
    }
}

// ---------- the thread ----------

/// Where the frames come from: the tap's consumer, or a test's queue.
pub(crate) trait Events {
    fn next(&self, wait: Duration) -> Result<TapEvent, RecvTimeoutError>;
}

impl Events for super::media::Consumer {
    fn next(&self, wait: Duration) -> Result<TapEvent, RecvTimeoutError> {
        self.recv_timeout(wait)
    }
}

/// Who a leg is, for its captions.
#[derive(Debug, Clone, Default, PartialEq)]
pub(crate) struct Speaker {
    pub participant: Option<String>,
    pub name: Option<String>,
}

/// What the loop does outside itself: send a frame to the call's legs, name a speaker, keep a caption, run a job.
pub(crate) trait Outside {
    fn send(&mut self, frame: Json);
    fn speaker(&mut self, leg: &str) -> Speaker;
    fn store(&mut self, leg: &str, seq: u64, speaker: &Speaker, text: &str);
    /// How many of `wanted` jobs may start now; each one started is then given to [`Self::spawn`], which frees its
    /// place when the job ends. The node caps the jobs of all its calls ([`Permits`]); by default there is no cap.
    fn reserve(&mut self, wanted: usize) -> usize {
        wanted
    }
    fn spawn(&mut self, job: Box<dyn FnOnce() + Send>);
    /// Whether `leg` is a voice agent's (`CltAgent`), whose audio is not transcribed; asked once a leg.
    fn agent(&mut self, _leg: &str) -> bool {
        false
    }
    /// The lines voice agents' legs said since the last call ([`said`]), in order: `(leg, text)`.
    fn said(&mut self) -> Vec<(Arc<str>, String)> {
        Vec::new()
    }
    /// Whether Assist listens in the call now (§2.8).
    fn listening(&self) -> bool {
        false
    }
    /// Whether a host keeps a transcript of the call now (plans/archive/Machine-Learning.md §2.9): each caption is
    /// stored as with `calls/captions@store`; off while a leg has not acknowledged its notice or withdrew.
    fn keeping(&self) -> bool {
        false
    }
    /// What `leg` said, its captions joined up to a pause, while Assist listens.
    fn heard(&mut self, _leg: &str, _text: &str) {}
}

/// The caption jobs running on a node, across its calls, against a cap: a provider that hangs past the timeout keeps
/// its job (and its service-pool thread) until the call returns, and this keeps those from taking the whole pool.
#[derive(Default)]
pub(crate) struct Permits {
    used: Mutex<usize>,
}

impl Permits {
    /// Takes up to `wanted` places under `cap`; how many it took.
    pub(crate) fn reserve(&self, wanted: usize, cap: usize) -> usize {
        let mut used = lock(&self.used);
        let taken = wanted.min(cap.saturating_sub(*used));
        *used += taken;
        taken
    }

    /// Gives one place back.
    pub(crate) fn release(&self) {
        let mut used = lock(&self.used);
        *used = used.saturating_sub(1);
    }
}

/// Runs a call's captions until `stop` is set or the events end (the room closed).
pub(crate) fn run(
    events: &dyn Events,
    outside: &mut dyn Outside,
    transcriber: &Arc<dyn Transcriber>,
    settings: &Settings,
    stop: &AtomicBool,
) {
    let mut captioner = Captioner::new(settings);
    let (done_tx, done_rx) = mpsc::channel::<(u64, Result<String, SpeechError>)>();
    let mut speakers: HashMap<Arc<str>, Speaker> = HashMap::new();
    let mut hearing = Hearing::default();
    let mut next_tick = Instant::now() + TICK;
    loop {
        if stop.load(Ordering::Acquire) {
            break;
        }
        // until the next tick, or sooner when a chunk times out first
        let until = captioner
            .pipeline
            .next_deadline()
            .map_or(next_tick, |deadline| deadline.min(next_tick));
        let wait = until.saturating_duration_since(Instant::now());
        match events.next(wait.max(Duration::from_millis(1))) {
            Ok(event) => captioner.take(&event),
            Err(RecvTimeoutError::Timeout) => {}
            Err(RecvTimeoutError::Disconnected) => break,
        }
        let now = Instant::now();
        if now >= next_tick {
            captioner.tick(&mut |leg| outside.agent(leg));
            next_tick += TICK;
            // far behind (a stall): skip ahead rather than ticking in a burst
            if now.saturating_duration_since(next_tick) > Duration::from_millis(200) {
                next_tick = now + TICK;
            }
        }
        while let Ok((id, result)) = done_rx.try_recv() {
            captioner.pipeline.finish(id, result);
        }
        captioner.pipeline.expire(now);
        let wanted = captioner.pipeline.wanted();
        let allowed = if wanted > 0 { outside.reserve(wanted) } else { 0 };
        for job in captioner.pipeline.start(now, allowed) {
            let done = done_tx.clone();
            let transcriber = Arc::clone(transcriber);
            outside.spawn(Box::new(move || {
                let result = transcriber.transcribe(&job.wav);
                if let Err(error) = &result {
                    tracing::debug!(
                        "call captions chunk {} of leg {} not transcribed: {error}",
                        job.seq,
                        job.leg
                    );
                }
                let _ = done.send((job.id, result));
            }));
        }
        let listening = outside.listening();
        if !listening {
            hearing.clear();
        }
        let store = settings.store || outside.keeping();
        for out in captioner.pipeline.drain() {
            send_out(
                outside,
                &mut speakers,
                store,
                out,
                listening.then_some((&mut hearing, now)),
            );
        }
        if listening {
            for (leg, said) in hearing.due(now, &|leg| captioner.busy(leg)) {
                outside.heard(&leg, &said);
            }
        }
        // a voice agent's lines: captions of its leg, never heard as requests
        for (leg, text) in outside.said() {
            let seq = captioner.pipeline.next_seq(&leg);
            let line = Out::Caption {
                leg,
                seq,
                text,
                ends: true,
            };
            send_out(outside, &mut speakers, store, line, None);
        }
    }
    if captioner.pipeline.dropped() > 0 {
        tracing::info!(
            "call captions: {} chunks dropped while the provider was behind",
            captioner.pipeline.dropped()
        );
    }
}

fn send_out(
    outside: &mut dyn Outside,
    speakers: &mut HashMap<Arc<str>, Speaker>,
    store: bool,
    out: Out,
    hearing: Option<(&mut Hearing, Instant)>,
) {
    match out {
        Out::Caption { leg, seq, text, ends } => {
            let speaker = speakers
                .entry(leg.clone())
                .or_insert_with(|| outside.speaker(&leg))
                .clone();
            if store {
                outside.store(&leg, seq, &speaker, &text);
            }
            outside.send(
                json!({"rtc": "caption", "leg": &*leg, "participant": speaker.participant,
                "name": speaker.name, "seq": seq, "text": text}),
            );
            if let Some(said) = hearing.and_then(|(hearing, now)| hearing.caption(&leg, &text, ends, now)) {
                outside.heard(&leg, &said);
            }
        }
        Out::Silent { leg, ends, failed } => {
            let Some((hearing, _)) = hearing else { return };
            if failed {
                hearing.gap(&leg);
            } else if let Some(said) = ends.then(|| hearing.end(&leg)).flatten() {
                outside.heard(&leg, &said);
            }
        }
        Out::Gap { leg, seq } => {
            if let Some((hearing, _)) = hearing {
                hearing.gap(&leg);
            }
            let speaker = speakers
                .entry(leg.clone())
                .or_insert_with(|| outside.speaker(&leg))
                .clone();
            outside.send(
                json!({"rtc": "caption", "leg": &*leg, "participant": speaker.participant, "seq": seq, "gap": true}),
            );
        }
        Out::Available => outside.send(json!({"rtc": "captions", "state": "on"})),
        Out::Unavailable { reason, message } => {
            tracing::warn!("call captions unavailable: {message}");
            outside.send(json!({"rtc": "captions", "state": "unavailable", "reason": reason, "message": message}));
        }
    }
}

// ---------- on the media node ----------

/// What `startCaptions` carries: who turned them on (their quota), what the notice names, whether Assist listens
/// (§2.8), and whether a transcript is kept now (`keep`, §2.9) with what the notice says of it (`transcript`: who
/// keeps it, whether each leg acknowledges, and whether it waits for one).
#[derive(Debug, Clone, Default)]
pub(crate) struct StartOptions {
    pub user_id: Option<String>,
    pub provider_label: String,
    pub local: bool,
    pub assist: bool,
    /// Assist talks with who calls it by name (docs/ai/Assist.md, "Talking in a call"): the notice says so.
    pub assist_live: bool,
    /// The legs Assist may watch while it talks ([`super::watch`]), `None` when no host lets it: the notice says that it may.
    pub watch: Option<Vec<String>>,
    pub keep: bool,
    pub transcript: Option<Json>,
}

/// A call's captions running on this node: its stop, whether Assist listens, and the way in for what its voice agents
/// said.
struct Running {
    stop: Arc<AtomicBool>,
    listening: Arc<AtomicBool>,
    keeping: Arc<AtomicBool>,
    said: mpsc::Sender<(Arc<str>, String)>,
}

fn calls_running() -> &'static Mutex<HashMap<String, Running>> {
    static RUNNING: OnceLock<Mutex<HashMap<String, Running>>> = OnceLock::new();
    RUNNING.get_or_init(|| Mutex::new(HashMap::new()))
}

/// The way in for what voice agents said in `room`, as a running call's captions take it ([`said`]), for a test that
/// runs the captions' loop itself.
#[cfg(test)]
pub(crate) fn said_in_test(room: &str) -> mpsc::Receiver<(Arc<str>, String)> {
    let (said, receiver) = mpsc::channel();
    lock(calls_running()).insert(
        room.to_string(),
        Running {
            stop: Arc::new(AtomicBool::new(false)),
            listening: Arc::new(AtomicBool::new(true)),
            keeping: Arc::new(AtomicBool::new(false)),
            said,
        },
    );
    receiver
}

/// A voice agent's leg of `room` said `text` (its audio starts playing now, [`super::agent`]): a caption of that leg
/// when the call's captions run on this node, else nothing.
pub(crate) fn said(room: &str, leg: &str, text: &str) {
    let text = text.trim();
    if text.is_empty() {
        return;
    }
    if let Some(running) = lock(calls_running()).get(room) {
        let _ = running.said.send((Arc::from(leg), text.to_string()));
    }
}

fn to_room(room: &str, frame: Json) {
    if let Err(code) = super::command(Command::ToRoom {
        room: room.to_string(),
        frame,
    }) {
        tracing::debug!("call captions frame for {room} not sent: {code}");
    }
}

/// The notice of a call's captions: who transcribes, and with `store` (or a transcript kept, `keep`) that the text is
/// kept, for how many days (`calls/captions@retention-days`, 0 for as long as the call's records are kept), so the
/// people of the call know (SEC-COM-85); a transcript's own notice (who keeps it, the acknowledgement) goes with it as
/// `transcript` (plans/archive/Machine-Learning.md §2.9).
pub(crate) fn notice_of(options: &StartOptions, store: bool, property: &dyn Fn(&str) -> String) -> Json {
    let mut notice =
        json!({"rtc": "captions", "state": "on", "provider": options.provider_label, "local": options.local});
    // Assist listens to the captions: the same notice names the provider that hears what people say (§2.8)
    if options.assist {
        notice["assist"] = Json::Bool(true);
        if options.assist_live {
            notice["assistLive"] = Json::Bool(true);
        }
        if options.watch.is_some() {
            notice["assistWatch"] = Json::Bool(true);
        }
    }
    if let Some(transcript) = options.transcript.as_ref().filter(|transcript| transcript.is_object()) {
        notice["transcript"] = transcript.clone();
    }
    if store || options.keep {
        notice["stored"] = Json::Bool(true);
        notice["retentionDays"] = json!(property("calls/captions@retention-days")
            .trim()
            .parse::<u64>()
            .unwrap_or(30));
    }
    notice
}

/// Starts a call's captions on this node: every leg is told they are on and who transcribes (the notice), before the
/// tap is attached, so no audio is taken before the notice is out; then the thread runs until [`stop`] or the room
/// closes. Already running, the notice goes out again. A start that fails tells the legs captions are unavailable,
/// with the reason, and takes the notice down.
pub(crate) fn start(factory: &Arc<ExecutionContextFactory>, room: &str, options: StartOptions) {
    let settings = Settings::from_properties(&moqui_core::context::conf_env::setting_or_property);
    let notice = notice_of(
        &options,
        settings.store,
        &moqui_core::context::conf_env::setting_or_property,
    );
    // everyone is told before a page is asked, and a page is asked no more before the notice goes
    let watch = options.watch.clone();
    if watch.is_none() {
        super::watch::permit(room, None);
    }
    // the table stays locked while the notice is sent, so a stop that follows sends its "off" after it
    let mut table = lock(calls_running());
    if let Some(running) = table.get(room) {
        running.listening.store(options.assist, Ordering::Release);
        running.keeping.store(options.keep, Ordering::Release);
        if set_notice(room, notice, true) && watch.is_some() {
            super::watch::permit(room, watch);
        }
        return;
    }
    if !set_notice(room, notice, true) {
        // no notice, no captions: the driver is gone or overloaded
        to_room(
            room,
            json!({"rtc": "captions", "state": "unavailable", "reason": "overloaded", "message": "the call's media server is busy"}),
        );
        return;
    }
    if watch.is_some() {
        super::watch::permit(room, watch);
    }
    // a paired node's room (E12) is that node's call: its services go down its link
    let (paired, call) = moqui_core::edge::media::split_room(room);
    let owner = moqui_core::edge::media::room_owner(room);
    let transcriber: Arc<dyn Transcriber> = if paired.is_some() || moqui_core::edge::settings(factory).edge_node() {
        // the agent runtime, the quota and the LlmCall are the local node's (plans/archive/Edge-Node.md §5.4)
        Arc::new(DelegatedTranscriber {
            factory: Arc::clone(factory),
            call: call.to_string(),
            owner: owner.clone(),
            user_id: options.user_id.clone(),
            language: settings.language.clone(),
            timeout: settings.timeout,
        })
    } else {
        Arc::new(LlmTranscriber {
            factory: Arc::clone(factory),
            user_id: options.user_id.clone(),
            language: settings.language.clone(),
            purpose: format!("captions:{call}"),
            timeout: settings.timeout,
            max_seconds: u32::try_from(settings.max_chunk.as_secs()).unwrap_or(30) + 1,
        })
    };
    let stop = Arc::new(AtomicBool::new(false));
    let listening = Arc::new(AtomicBool::new(options.assist));
    let keeping = Arc::new(AtomicBool::new(options.keep));
    let (said_tx, said_rx) = mpsc::channel();
    table.insert(
        room.to_string(),
        Running {
            stop: Arc::clone(&stop),
            listening: Arc::clone(&listening),
            keeping: Arc::clone(&keeping),
            said: said_tx,
        },
    );
    drop(table);
    let factory = Arc::clone(factory);
    let room_id = room.to_string();
    let call = call.to_string();
    // the thread attaches, so the caller (the rtc-signal handler) never waits on the driver
    let spawned = std::thread::Builder::new()
        .name("moqui-rtc-captions".to_string())
        .spawn(move || {
            match super::media::attach(&room_id, Kinds::Audio, TAP_QUEUE) {
                Ok(consumer) => {
                    let cap = (factory.service_pools().sizes().0 / 2).max(1);
                    let mut outside = NodeOutside {
                        factory: Arc::clone(&factory),
                        room: room_id.clone(),
                        call,
                        owner,
                        cap,
                        listening,
                        keeping,
                        every: settings.store,
                        said: said_rx,
                        hearer: None,
                    };
                    run(&consumer, &mut outside, &transcriber, &settings, &stop);
                    if consumer.dropped() > 0 {
                        tracing::info!("call {room_id} captions: {} frames dropped while behind", consumer.dropped());
                    }
                }
                Err(code) => {
                    tracing::warn!("call {room_id} captions did not start: {code}");
                    let mut table = lock(calls_running());
                    if table.get(&room_id).is_some_and(|running| Arc::ptr_eq(&running.stop, &stop)) {
                        table.remove(&room_id);
                        set_notice(
                            &room_id,
                            json!({"rtc": "captions", "state": "unavailable", "reason": code, "message": "the call's audio could not be reached"}),
                            false,
                        );
                    }
                }
            }
            let mut table = lock(calls_running());
            if table.get(&room_id).is_some_and(|running| Arc::ptr_eq(&running.stop, &stop)) {
                table.remove(&room_id);
            }
        });
    if let Err(err) = spawned {
        tracing::error!("call {room} captions did not start, the thread did not: {err}");
        let mut table = lock(calls_running());
        table.remove(room);
        set_notice(
            room,
            json!({"rtc": "captions", "state": "unavailable", "reason": "overloaded", "message": "the call's media server is busy"}),
            false,
        );
    }
}

/// Stops a call's captions on this node; the legs are told they are off, and later joiners get no notice. (Told here,
/// not by the thread as it ends, so a quick start again is not undone by the old thread.)
pub(crate) fn stop(room: &str) {
    if let Some(running) = lock(calls_running()).remove(room) {
        running.stop.store(true, Ordering::Release);
    }
    set_notice(room, json!({"rtc": "captions", "state": "off"}), false);
}

/// A captions frame every leg gets now; kept (the notice that they are on), each leg gets it when it joins too, and
/// one not kept (off, unavailable at the start) takes that down. Whether the driver took it.
fn set_notice(room: &str, frame: Json, keep: bool) -> bool {
    match super::command(Command::RoomNotice {
        room: room.to_string(),
        kind: NoticeKind::Captions,
        frame,
        keep,
    }) {
        Ok(()) => true,
        Err(code) => {
            tracing::warn!("call captions notice for {room} not set: {code}");
            false
        }
    }
}

/// The caption jobs of every call on this node.
fn node_permits() -> &'static Permits {
    static PERMITS: OnceLock<Permits> = OnceLock::new();
    PERMITS.get_or_init(Permits::default)
}

/// The node's side: frames through the driver, speakers and stored captions through the services' entities, jobs on
/// the service pool.
struct NodeOutside {
    factory: Arc<ExecutionContextFactory>,
    /// The driver's room, keyed by node for a paired node's call (E12).
    room: String,
    /// The call's id, for the services.
    call: String,
    /// Whose call: a paired node's runs its services as that node's.
    owner: moqui_core::edge::owner::Owner,
    /// The most caption jobs of all calls at once: half the service pool's workers.
    cap: usize,
    /// Assist listens in the call (`startCaptions` with `assist`).
    listening: Arc<AtomicBool>,
    /// A transcript is kept now (`startCaptions` with `keep`).
    keeping: Arc<AtomicBool>,
    /// This node keeps every caption (`calls/captions@store`): told to `store#CallTranscript`, which keeps a caption
    /// that is not the transcript's only then.
    every: bool,
    /// What the call's voice agents said ([`said`]).
    said: mpsc::Receiver<(Arc<str>, String)>,
    /// What legs said, to `hear#CallAssist` in order; started with the first.
    hearer: Option<Hearer>,
}

/// What legs waiting to be heard by `hear#CallAssist` a call holds; past it one is dropped (a warning).
const HEAR_QUEUE: usize = 16;

/// `hear#CallAssist` for one call's captions, one call at a time in the order the legs said things, on a thread of
/// its own: a leg's name alone ("Pip.") is decided before its next words, which it makes the request. It ends when the
/// call's captions do (the sender dropped).
pub(crate) struct Hearer {
    sender: mpsc::SyncSender<Said>,
}

/// What a leg said, or (`ask`: `task`, `interrupt` or `cancel`) asked in its live conversation with Assist.
#[derive(Debug, Clone, PartialEq)]
pub(crate) struct Said {
    pub leg: String,
    pub text: String,
    pub ask: Option<String>,
}

impl Hearer {
    pub(crate) fn start(factory: &Arc<ExecutionContextFactory>, room: &str, call: &str) -> Option<Hearer> {
        let (sender, receiver) = mpsc::sync_channel::<Said>(HEAR_QUEUE);
        let factory = Arc::clone(factory);
        let owner = moqui_core::edge::media::room_owner(room);
        let call_id = call.to_string();
        let spawned = std::thread::Builder::new()
            .name("moqui-rtc-assist-hear".to_string())
            .spawn(move || {
                for Said { leg, text, ask } in receiver {
                    let context = factory.new_context();
                    let _entered = context.enter();
                    let _authz = context.disable_authz();
                    let mut parameters = BTreeMap::from([
                        ("callSessionId".to_string(), Value::string(&call_id)),
                        ("callLegId".to_string(), Value::string(&leg)),
                        ("text".to_string(), Value::string(&text)),
                    ]);
                    if let Some(ask) = &ask {
                        parameters.insert("askKind".to_string(), Value::string(ask));
                    }
                    let heard = moqui_core::edge::owner::with(owner.clone(), || service(HEAR_SERVICE, &parameters));
                    if let Err(error) = heard {
                        tracing::warn!(
                            "Assist in call {call_id}: what leg {leg} said was not heard: {}",
                            error.message()
                        );
                    }
                }
            });
        match spawned {
            Ok(_) => Some(Hearer { sender }),
            Err(error) => {
                tracing::error!("Assist in call {call}: its hearing thread did not start: {error}");
                None
            }
        }
    }

    /// What was said, to be heard in its turn. One dropped is logged; false when the hearing ended.
    pub(crate) fn hear(&self, call: &str, said: Said) -> bool {
        let leg = said.leg.clone();
        match self.sender.try_send(said) {
            Ok(()) => true,
            Err(mpsc::TrySendError::Full(_)) => {
                tracing::warn!("Assist in call {call}: what leg {leg} said was dropped, {HEAR_QUEUE} wait to be heard");
                true
            }
            Err(mpsc::TrySendError::Disconnected(_)) => {
                tracing::warn!("Assist in call {call}: what leg {leg} said was dropped, its hearing ended");
                false
            }
        }
    }
}

/// Gives a job's place back when the job ends, or when it is dropped without running (a full pool queue).
struct Release;

impl Drop for Release {
    fn drop(&mut self) {
        node_permits().release();
    }
}

impl Outside for NodeOutside {
    fn send(&mut self, frame: Json) {
        to_room(&self.room, frame);
    }

    fn speaker(&mut self, leg: &str) -> Speaker {
        let leg = leg.to_string();
        let owner = self.owner.clone();
        let found = self.factory.service_pools().call(move || {
            let _authz = ExecutionContext::with_current(ExecutionContext::disable_authz);
            moqui_core::edge::owner::with(owner, || speaker_of(&leg))
        });
        found.unwrap_or_else(|err| {
            tracing::debug!("call captions speaker not found: {}", err.message());
            Speaker::default()
        })
    }

    fn store(&mut self, leg: &str, seq: u64, speaker: &Speaker, text: &str) {
        super::note(
            &self.factory,
            &self.room,
            STORE_SERVICE,
            vec![
                ("callSessionId", Value::string(&self.call)),
                ("callLegId", Value::string(leg)),
                ("segment", Value::I64(i64::try_from(seq).unwrap_or(0))),
                ("speaker", Value::string(speaker.name.clone().unwrap_or_default())),
                ("text", Value::string(text)),
                ("captionsStore", Value::Bool(self.every)),
            ],
        );
    }

    fn reserve(&mut self, wanted: usize) -> usize {
        node_permits().reserve(wanted, self.cap)
    }

    fn spawn(&mut self, job: Box<dyn FnOnce() + Send>) {
        let release = Release;
        self.factory.service_pools().spawn("call captions", move || {
            let _release = release;
            job();
            Ok(())
        });
    }

    fn agent(&mut self, leg: &str) -> bool {
        super::agent::is_running(&self.room, leg)
    }

    fn said(&mut self) -> Vec<(Arc<str>, String)> {
        self.said.try_iter().collect()
    }

    fn listening(&self) -> bool {
        self.listening.load(Ordering::Acquire)
    }

    fn keeping(&self) -> bool {
        self.keeping.load(Ordering::Acquire)
    }

    fn heard(&mut self, leg: &str, text: &str) {
        if self.hearer.is_none() {
            self.hearer = Hearer::start(&self.factory, &self.room, &self.call);
        }
        let Some(hearer) = &self.hearer else { return };
        let said = Said {
            leg: leg.to_string(),
            text: text.to_string(),
            ask: None,
        };
        if !hearer.hear(&self.call, said) {
            self.hearer = None;
        }
    }
}

/// The participant of a leg and the name the call shows for them, by `get#CaptionSpeaker` (on an edge node, its local
/// node's, plans/archive/Edge-Node.md §5.4).
fn speaker_of(leg: &str) -> Result<Speaker, moqui_core::context::Error> {
    let parameters = BTreeMap::from([("callLegId".to_string(), Value::string(leg))]);
    let out = service(SPEAKER_SERVICE, &parameters)?;
    let text = |name: &str| out.get(name).map(to_plain_string).filter(|value| !value.is_empty());
    Ok(Speaker {
        participant: text("callParticipantId"),
        name: text("name"),
    })
}

/// A service in this thread's context, for the call whose owner's scope it is in: its result, or its errors as one, kept apart from the context's own errors,
/// which stay.
fn service(
    name: &str,
    parameters: &BTreeMap<String, Value>,
) -> Result<BTreeMap<String, Value>, moqui_core::context::Error> {
    ExecutionContext::with_current(|ec| ec.message().push_errors());
    let out = moqui_core::edge::delegate::sync_for_owner(name, parameters);
    let errors = ExecutionContext::with_current(|ec| {
        let mut messages = ec.message();
        let errors = messages.errors().to_vec();
        messages.clear_errors();
        messages.pop_errors();
        errors
    })
    .unwrap_or_default();
    match out {
        Ok(_) if !errors.is_empty() => Err(moqui_core::context::Error::new(errors.join("; "))),
        other => other,
    }
}

const SPEAKER_SERVICE: &str = "org.moqui.call.CallCaptionServices.get#CaptionSpeaker";
const STORE_SERVICE: &str = "org.moqui.call.CallCaptionServices.store#CallTranscript";
const TRANSCRIBE_SERVICE: &str = "org.moqui.call.CallCaptionServices.transcribe#CaptionAudio";
const HEAR_SERVICE: &str = "org.moqui.call.CallCaptionServices.hear#CallAssist";

/// The model bound to `transcribe-live`, else to `transcribe`.
struct LlmTranscriber {
    factory: Arc<ExecutionContextFactory>,
    user_id: Option<String>,
    language: Option<String>,
    purpose: String,
    timeout: Duration,
    /// The longest chunk, `calls/captions@chunk-seconds`, and a second.
    max_seconds: u32,
}

impl Transcriber for LlmTranscriber {
    fn transcribe(&self, wav: &[u8]) -> Result<String, SpeechError> {
        moqui_core::llm_hooks::transcribe(
            &self.factory,
            &SpeechRequest {
                audio: wav,
                media_type: "audio/wav",
                language: self.language.as_deref(),
                prompt: None,
                user_id: self.user_id.as_deref(),
                purpose: &self.purpose,
                feature: LIVE_FEATURE,
                timeout: Some(self.timeout),
                max_seconds: Some(self.max_seconds),
                progress: None,
            },
        )
    }
}

/// On an edge node, and for a paired node's call on an all-in-one node (E12): `transcribe#CaptionAudio`, which runs on
/// the local node (delegated), with the chunk as base64.
struct DelegatedTranscriber {
    factory: Arc<ExecutionContextFactory>,
    call: String,
    owner: moqui_core::edge::owner::Owner,
    user_id: Option<String>,
    language: Option<String>,
    timeout: Duration,
}

impl Transcriber for DelegatedTranscriber {
    fn transcribe(&self, wav: &[u8]) -> Result<String, SpeechError> {
        use base64::Engine as _;
        let mut parameters = BTreeMap::from([
            ("callSessionId".to_string(), Value::string(&self.call)),
            (
                "audioBase64".to_string(),
                Value::string(base64::engine::general_purpose::STANDARD.encode(wav)),
            ),
            (
                "timeoutSeconds".to_string(),
                Value::I64(i64::try_from(self.timeout.as_secs()).unwrap_or(20)),
            ),
        ]);
        if let Some(user) = &self.user_id {
            parameters.insert("userId".to_string(), Value::string(user));
        }
        if let Some(language) = &self.language {
            parameters.insert("language".to_string(), Value::string(language));
        }
        let run = || {
            let _authz = ExecutionContext::with_current(ExecutionContext::disable_authz);
            moqui_core::edge::owner::with(self.owner.clone(), || service(TRANSCRIBE_SERVICE, &parameters))
        };
        // a caption job runs on the service pool, in a context of its own
        let out = if ExecutionContext::with_current(|_| ()).is_some() {
            run()
        } else {
            let context = self.factory.new_context();
            let _entered = context.enter();
            run()
        };
        let out = out.map_err(|err| SpeechError::new("failed", err.message().to_string()))?;
        let text = |name: &str| out.get(name).map(to_plain_string).unwrap_or_default();
        match text("errorCode").as_str() {
            "" => Ok(text("text")),
            code => Err(SpeechError::new(speech_code(code), text("errorMessage"))),
        }
    }
}

/// A refusal's code as `SpeechError` names it; one it does not know is `failed`.
fn speech_code(code: &str) -> &'static str {
    match code {
        "notBuiltIn" => "notBuiltIn",
        "notConfigured" => "notConfigured",
        "invalid" => "invalid",
        "quota" => "quota",
        "timeout" => "timeout",
        "notAllowed" => "notAllowed",
        "refused" => "refused",
        _ => "failed",
    }
}

#[cfg(test)]
#[path = "captions_tests.rs"]
mod tests;
