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

//! The helper's link, the protocol's [`Layer`] over moqui-helper's supervisor (plans/archive/ML-Helper.md §2.1;
//! docs/interfaces/Ml-Helper.md): its output framed as it is read and each message routed to the call it answers, its
//! hello agreed and answered, its configure sent, its heartbeat (a status asked every [`super::HEARTBEAT`], hung after
//! [`super::HEARTBEATS_MISSED`] in a row unanswered), and its end failing every call in flight.

use std::collections::HashMap;
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::mpsc::{self, Receiver, RecvTimeoutError, Sender};
use std::sync::{Arc, Condvar, Mutex};
use std::time::{Duration, Instant};

use moqui_helper::process::{Ended, Framing, Handshake, HangPolicy, Layer, Link, NoAnswerCount, SendError};
use moqui_lib::sync::lock;
use moqui_ml_proto::frame::{write_frame, Frame, FrameDecoder};
use moqui_ml_proto::message::{
    discard, paces_chunks, read_hello, refusal, says_ready_status, Body, Configure, Envelope, Hello, LogLevel, Status,
    CHUNKS_AHEAD, CHUNK_BYTES_AHEAD,
};

use super::{HEARTBEAT, HEARTBEATS_MISSED};

/// This server's version, which a helper's hello is compared with (with its revision, moqui-core's `git_revision`).
pub(super) const SERVER_VERSION: &str = env!("CARGO_PKG_VERSION");

/// Why the helper of `hello` is not of this server's build (its `version` and source `revision`): a warning that names
/// both and how to rebuild the helper, or none when they agree. A hello without a revision (a helper from before the
/// hello carried one) is of an unknown revision. Not a refusal: the protocol versions decide whether the helper is used.
pub(super) fn build_difference(hello: &Hello, version: &str, revision: &str) -> Option<String> {
    let theirs = hello.revision.as_deref().unwrap_or("unknown");
    if hello.version == version && theirs == revision {
        return None;
    }
    Some(format!(
        "the ML helper is of another build than this server: the helper {} (revision {theirs}), the server {version} \
         (revision {revision}). It is used, since its protocol agrees, but it runs its own build's engine: build it \
         with the server (./moq build, with --ml-helper cuda for the CUDA helper; cargo build -p \
         moqui-ml-helper for a development build), or install the one built with this server beside it",
        hello.version
    ))
}

/// Logs `difference` of the helper `label` said `hello` once a process: not again at each start of the same build.
fn warn_build_once(label: &str, hello: &Hello, difference: &str) {
    static WARNED: Mutex<Vec<String>> = Mutex::new(Vec::new());
    let key = format!(
        "{label}|{}|{}",
        hello.version,
        hello.revision.as_deref().unwrap_or("unknown")
    );
    let mut warned = lock(&WARNED);
    if !warned.contains(&key) {
        warned.push(key);
        drop(warned);
        tracing::warn!("{label}: {difference}");
    }
}

/// What a call's channel gets: a message of its call, or the helper's end.
pub(super) enum Reply {
    Message(Box<Envelope>),
    Lost(String),
}

/// Why no helper is ready: its program not found, a helper that cannot be used as it is installed (refused at its
/// hello, not started), or for now (starting, ended before its hello, stopping).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) enum Unready {
    NotFound,
    Unusable,
    ForNow,
}

/// Why no helper is ready, and of which kind.
#[derive(Clone, Debug)]
pub(super) struct NotReady {
    pub(super) why: String,
    pub(super) kind: Unready,
}

impl NotReady {
    pub(super) fn for_now(why: impl Into<String>) -> NotReady {
        NotReady {
            why: why.into(),
            kind: Unready::ForNow,
        }
    }
}

/// The chunks of one call that may wait for its caller: what a helper that paces them sends ahead, twice over for those
/// under way as a call is canceled; and a helper from before [`moqui_ml_proto::PACES_CHUNKS`], about 5 min of speech. A
/// helper past it is out of step, and the call fails rather than fill the server's memory.
const CHUNKS_KEPT: u64 = 4 * CHUNKS_AHEAD;
const CHUNKS_KEPT_UNPACED: u64 = 4096;
/// The bytes of samples in them.
const CHUNK_BYTES_KEPT: u64 = 16 * CHUNK_BYTES_AHEAD;

/// The chunks of a call that wait for its caller, and their bytes.
#[derive(Default)]
struct Waiting {
    chunks: AtomicU64,
    bytes: AtomicU64,
}

/// A call's way to its caller.
struct Pending {
    reply: Sender<Reply>,
    waiting: Arc<Waiting>,
}

/// A call's answers, for its caller.
pub(super) struct Answers {
    replies: Receiver<Reply>,
    waiting: Arc<Waiting>,
}

/// The bytes of a chunk's samples; `None` for another message.
fn chunk_bytes(message: &Envelope) -> Option<u64> {
    match &message.body {
        Body::Chunk(chunk) => Some(chunk.payload_bytes()),
        _ => None,
    }
}

impl Answers {
    pub(super) fn recv_timeout(&self, wait: Duration) -> Result<Reply, RecvTimeoutError> {
        let reply = self.replies.recv_timeout(wait)?;
        if let Reply::Message(message) = &reply {
            if let Some(bytes) = chunk_bytes(message) {
                self.waiting.chunks.fetch_sub(1, Ordering::SeqCst);
                self.waiting.bytes.fetch_sub(bytes, Ordering::SeqCst);
            }
        }
        Ok(reply)
    }
}

#[derive(Default)]
struct State {
    decoder: FrameDecoder,
    /// The first frame of this run, its hello, until the handshake reads it.
    hello_frame: Option<Frame>,
    /// This run's first frame came.
    hello_seen: bool,
    /// The hello of the helper that runs, once agreed.
    hello: Option<Hello>,
    ready: bool,
    /// This run said hello.
    ready_this_run: bool,
    /// Why no helper is there (not installed, refused, ended before its hello), until one is ready.
    unavailable: Option<NotReady>,
    /// Why the stream is out of step, once it is: the helper is killed.
    broken: Option<String>,
    /// The calls waiting for their answers.
    pending: HashMap<u64, Pending>,
    /// Whether the helper that runs sends a call's chunks as its caller takes them.
    paced: bool,
    /// The heartbeat's call and when it was sent, while it waits.
    heartbeat: Option<(u64, Instant)>,
    /// When the last heartbeat was sent.
    beat_at: Option<Instant>,
    /// The last status and when it came.
    status: Option<(Instant, Status)>,
    /// The status a helper of [`moqui_ml_proto::READY_STATUS`] says unasked once its engine is ready, until the
    /// handshake takes it.
    ready_status: Option<Status>,
    /// When a message that changes what is loaded (an open, a close, an unload) was last sent: a status from before it
    /// is not fresh.
    changed_at: Option<Instant>,
    /// The closes that found the queue to this run full, as their bytes: sent once it reads again ([`Wire::pay`]). One
    /// unsaid would leave its session taken for as long as the helper runs.
    owed: Vec<Vec<u8>>,
}

/// The link of one supervised helper (its runs, one after another).
pub(super) struct Wire {
    link: Arc<Link>,
    configure: Configure,
    hello_wait: Duration,
    state: Mutex<State>,
    changed: Condvar,
    next_call: AtomicU64,
    /// The helper's runs ended: a session of an earlier run is closed. Changed only under `state`'s lock, where every
    /// message of a session or a call is checked against it and queued, so none reaches a later run of the helper.
    generation: AtomicU64,
    watchdog: NoAnswerCount,
}

impl Wire {
    /// The configure it sends its helper.
    #[cfg(test)]
    pub(super) fn configure(&self) -> &Configure {
        &self.configure
    }

    /// The files locations its helper was configured with.
    pub(super) fn configure_files_locations(&self) -> &[std::path::PathBuf] {
        &self.configure.files_locations
    }

    pub(super) fn new(program: &str, configure: Configure, hello_wait: Duration) -> Arc<Wire> {
        Arc::new(Wire {
            link: Link::new(format!("ML helper ({program})")),
            configure,
            hello_wait,
            state: Mutex::new(State::default()),
            changed: Condvar::new(),
            next_call: AtomicU64::new(1),
            generation: AtomicU64::new(0),
            watchdog: NoAnswerCount::new(HEARTBEATS_MISSED),
        })
    }

    pub(super) fn link(&self) -> &Arc<Link> {
        &self.link
    }

    pub(super) fn next_call(&self) -> u64 {
        self.next_call.fetch_add(1, Ordering::SeqCst)
    }

    pub(super) fn generation(&self) -> u64 {
        self.generation.load(Ordering::SeqCst)
    }

    pub(super) fn is_ready(&self) -> bool {
        lock(&self.state).ready
    }

    pub(super) fn hello(&self) -> Option<Hello> {
        lock(&self.state).hello.clone()
    }

    /// The last status the helper gave, and how long ago (as old as can be when something changed since).
    pub(super) fn last_status(&self) -> Option<(Duration, Status)> {
        let state = lock(&self.state);
        let changed_at = state.changed_at;
        state.status.as_ref().map(|(at, status)| {
            let age = if changed_at.is_some_and(|changed| changed >= *at) {
                Duration::MAX
            } else {
                at.elapsed()
            };
            (age, status.clone())
        })
    }

    pub(super) fn child_id(&self) -> Option<u32> {
        self.link.child_id()
    }

    pub(super) fn spawns(&self) -> u32 {
        self.link.spawns()
    }

    /// Waits until the helper is ready, or why it is not: not there, refused, past `until`, or `give_up`.
    pub(super) fn wait_ready(
        &self,
        until: Instant,
        give_up: Option<&(dyn Fn() -> bool + Sync)>,
    ) -> Result<(), NotReady> {
        let mut state = lock(&self.state);
        loop {
            if state.ready {
                return Ok(());
            }
            if let Some(not_ready) = &state.unavailable {
                return Err(not_ready.clone());
            }
            if self.link.is_stopping() {
                return Err(NotReady::for_now("the ML helper is stopping"));
            }
            let now = Instant::now();
            if now >= until || give_up.is_some_and(|give_up| give_up()) {
                return Err(NotReady::for_now(format!(
                    "the ML helper did not start in time{}",
                    tail(&self.link.log_tail())
                )));
            }
            state = self
                .changed
                .wait_timeout(state, (until - now).min(Duration::from_millis(25)))
                .unwrap_or_else(std::sync::PoisonError::into_inner)
                .0;
        }
    }

    /// Writes `message` to the helper as it is: the handshake's, before the helper is ready.
    ///
    /// # Errors
    ///
    /// It is not a frame (a spill that failed), or the helper is not running or not reading.
    fn send(&self, message: &Envelope) -> Result<(), String> {
        self.send_checked(message, |_| Ok(()))
    }

    /// Writes `message` to the helper once it is ready, and, with `generation`, only to the run it names (a session's
    /// message): checked and queued under the state's lock, which a run's end takes to change the generation, so a
    /// message never reaches a later run's helper (before its welcome, which would end it, or a session of the same
    /// number there).
    ///
    /// # Errors
    ///
    /// The helper is not ready or was started again since, or as [`Wire::send`].
    pub(super) fn send_ready(&self, message: &Envelope, generation: Option<u64>) -> Result<(), String> {
        self.send_checked(message, |state| self.check_ready(state, generation))
    }

    fn check_ready(&self, state: &State, generation: Option<u64>) -> Result<(), String> {
        if generation.is_some_and(|generation| generation != self.generation()) {
            return Err("the ML helper was started again since this session opened".to_string());
        }
        if !state.ready {
            return Err(format!(
                "the ML helper is not running now (it is starting){}",
                tail(&self.link.log_tail())
            ));
        }
        Ok(())
    }

    /// `message` framed (spilled when its payload is past the limit), then `check`ed and queued under the state's lock.
    fn send_checked(
        &self,
        message: &Envelope,
        check: impl FnOnce(&mut State) -> Result<(), String>,
    ) -> Result<(), String> {
        let spill = self.configure.spill.as_deref();
        let frame = message.to_frame(spill).map_err(|error| error.to_string())?;
        let mut bytes = Vec::with_capacity(frame.header.len() + frame.payload.len() + 8);
        let framed = write_frame(&mut bytes, &frame.header, &frame.payload);
        let sent = framed.map_err(|error| error.to_string()).and_then(|()| {
            let mut state = lock(&self.state);
            check(&mut state)?;
            if matches!(message.body, Body::Open { .. } | Body::Close | Body::Unload { .. }) {
                state.changed_at = Some(Instant::now());
            }
            let close = matches!(message.body, Body::Close).then(|| bytes.clone());
            match (self.link.send_bytes(bytes), close) {
                (Ok(()), _) => Ok(()),
                (Err(SendError::Full), Some(close)) => {
                    state.owed.push(close);
                    Ok(())
                }
                (Err(SendError::Full), None) => Err("the ML helper is not reading its input".to_string()),
                (Err(SendError::Closed), _) => {
                    Err(format!("the ML helper is not running{}", tail(&self.link.log_tail())))
                }
            }
        });
        if sent.is_err() {
            if let Some(spill) = spill {
                discard(&frame, spill);
            }
        }
        sent
    }

    /// Sends the closes that are owed, as far as the queue takes them: with each message of the helper, whose answers to
    /// the heartbeat come as long as it runs.
    fn pay(&self, state: &mut State) {
        while let Some(close) = state.owed.pop() {
            if self.link.send_bytes(close.clone()).is_err() {
                state.owed.push(close);
                return;
            }
        }
    }

    /// Sends a call to the ready helper (with `generation`, only to that run), its answers on the channel given back
    /// with the generation it went to.
    pub(super) fn request(&self, message: &Envelope, generation: Option<u64>) -> Result<(u64, Answers), String> {
        let call = message.call.expect("a request has its call");
        let (reply, replies) = mpsc::channel();
        let waiting = Arc::new(Waiting::default());
        let pending = Pending {
            reply,
            waiting: Arc::clone(&waiting),
        };
        let mut sent_to = 0;
        let sent = self.send_checked(message, |state| {
            self.check_ready(state, generation)?;
            sent_to = self.generation();
            state.pending.insert(call, pending);
            Ok(())
        });
        if let Err(why) = sent {
            lock(&self.state).pending.remove(&call);
            return Err(why);
        }
        Ok((sent_to, Answers { replies, waiting }))
    }

    /// A cancel of `call` (asked to stop, with `ask`); nothing when it is not in flight (answered, or of a run that
    /// ended).
    pub(super) fn cancel(&self, call: u64, ask: bool) {
        if call == 0 {
            return;
        }
        let _ = self.send_checked(&Envelope::of_call(call, Body::Cancel { ask }), |state| {
            if state.ready && state.pending.contains_key(&call) {
                Ok(())
            } else {
                Err(String::new())
            }
        });
    }

    /// The status the helper says once its engine is ready, waited for until `until` and while the
    /// helper runs; `None` when it did not come.
    fn ready_status(&self, until: Instant) -> Option<Status> {
        let mut state = lock(&self.state);
        loop {
            if let Some(status) = state.ready_status.take() {
                return Some(status);
            }
            if self.link.is_stopping() {
                return None;
            }
            if self.link.is_ended() {
                tracing::warn!(
                    "{}: the ML helper ended after its configure, before it said it was ready{}",
                    self.link.label(),
                    tail(&self.link.log_tail())
                );
                return None;
            }
            if Instant::now() >= until {
                tracing::warn!(
                    "{}: the ML helper did not say it was ready after its configure in {} s; it is killed",
                    self.link.label(),
                    self.hello_wait.as_secs()
                );
                return None;
            }
            state = self
                .changed
                .wait_timeout(state, Duration::from_millis(50))
                .unwrap_or_else(std::sync::PoisonError::into_inner)
                .0;
        }
    }

    /// No one waits for `call` any more: what the helper still sends of it is dropped, and is not held back.
    pub(super) fn forget(&self, call: u64) {
        let known = lock(&self.state).pending.remove(&call).is_some();
        if known {
            self.taken(call, u64::MAX, None);
        }
    }

    /// Tells a helper that paces its chunks that the caller of `call` (sent to the run `generation`) has taken `chunks`
    /// of them.
    pub(super) fn taken(&self, call: u64, chunks: u64, generation: Option<u64>) {
        let _ = self.send_checked(&Envelope::of_call(call, Body::Taken { chunks }), |state| {
            self.check_ready(state, generation)?;
            if state.paced {
                Ok(())
            } else {
                Err(String::new())
            }
        });
    }

    /// Fails `call`, `chunks` of whose chunks wait for its caller: the helper sends without regard to it.
    fn give_up(&self, call: u64, reply: &Sender<Reply>, chunks: u64) {
        tracing::error!(
            "{}: a call is stopped: {chunks} chunks of its answer wait for its caller",
            self.link.label()
        );
        lock(&self.state).pending.remove(&call);
        let _ = self.send_ready(&Envelope::of_call(call, Body::Cancel { ask: false }), None);
        let _ = reply.send(Reply::Lost(
            "the ML helper sent its answer faster than it was taken".to_string(),
        ));
    }

    /// A message of the helper, routed.
    fn route(&self, message: Envelope) {
        self.watchdog.answered();
        if let Body::Log(record) = &message.body {
            let model = record.model.as_deref().unwrap_or("");
            let text = &record.message;
            match record.level {
                LogLevel::Trace => tracing::trace!(model, "{text}"),
                LogLevel::Debug => tracing::debug!(model, "{text}"),
                LogLevel::Info => tracing::info!(model, "{text}"),
                LogLevel::Warn => tracing::warn!(model, "{text}"),
                LogLevel::Error => tracing::error!(model, "{text}"),
            }
            return;
        }
        let mut state = lock(&self.state);
        self.pay(&mut state);
        if let Body::Status(status) = &message.body {
            state.status = Some((Instant::now(), status.clone()));
            if message.call.is_none() && !state.ready {
                // the helper's engine is ready (READY_STATUS), for the handshake waiting on it
                state.ready_status = Some(status.clone());
                self.changed.notify_all();
            }
            if message.call.is_some() && state.heartbeat.is_some_and(|(call, _)| Some(call) == message.call) {
                state.heartbeat = None;
                return;
            }
        }
        let Some(call) = message.call else {
            if let Body::Error { message } = &message.body {
                tracing::warn!("{}: {message}", self.link.label());
            }
            return;
        };
        let last = !matches!(message.body, Body::Chunk(_));
        let reply = if last {
            state.pending.remove(&call)
        } else {
            state.pending.get(&call).map(|pending| Pending {
                reply: pending.reply.clone(),
                waiting: Arc::clone(&pending.waiting),
            })
        };
        let most = if state.paced { CHUNKS_KEPT } else { CHUNKS_KEPT_UNPACED };
        drop(state);
        match reply {
            Some(Pending { reply, waiting }) => {
                if let Some(bytes) = chunk_bytes(&message) {
                    let chunks = waiting.chunks.fetch_add(1, Ordering::SeqCst);
                    let before = waiting.bytes.fetch_add(bytes, Ordering::SeqCst);
                    if chunks >= most || (chunks > 0 && before.saturating_add(bytes) > CHUNK_BYTES_KEPT) {
                        self.give_up(call, &reply, chunks);
                        return;
                    }
                }
                if let Err(mpsc::SendError(Reply::Message(unsent))) = reply.send(Reply::Message(Box::new(message))) {
                    if let (Body::Opened, Some(session)) = (&unsent.body, unsent.session) {
                        // its caller went: the session is let go at once
                        let _ = self.send_ready(&Envelope::on_session(None, session, Body::Close), None);
                    }
                }
            }
            None => {
                if let (Body::Opened, Some(session)) = (&message.body, message.session) {
                    // an open whose caller gave up after the helper opened it
                    let _ = self.send_ready(&Envelope::on_session(None, session, Body::Close), None);
                }
            }
        }
    }
}

/// `hello`'s devices with what the helper's ready `status` says of each that its hello did not: an integrated GPU's probe
/// against the CPU (plans/archive/Candle-Vulkan.md VK4), which `ml@device` `auto` takes it by.
pub(super) fn take_weighed(hello: &mut Hello, status: &Status) {
    for device in &mut hello.devices {
        if let Some(said) = status.devices.iter().find(|said| said.kind == device.kind) {
            device.beats_cpu = said.beats_cpu;
        }
    }
}

/// The last log lines of the helper, said after a reason.
fn tail(lines: &[String]) -> String {
    let last: Vec<&str> = lines.iter().rev().take(5).rev().map(String::as_str).collect();
    if last.is_empty() {
        String::new()
    } else {
        format!(" (its last log lines: {})", last.join(" | "))
    }
}

impl Layer for Wire {
    fn args(&self) -> Result<Vec<String>, String> {
        Ok(Vec::new())
    }

    fn framing(&self) -> Framing {
        Framing::Bytes
    }

    fn install_hint(&self) -> String {
        "the built-in engine runs in moqui-ml-helper: install it beside the server's binary or on the PATH (cargo build \
         -p moqui-ml-helper), or name it in ml@helper"
            .to_string()
    }

    fn started(&self) {
        let mut state = lock(&self.state);
        state.decoder = FrameDecoder::new();
        state.hello_frame = None;
        state.hello_seen = false;
        state.ready = false;
        state.ready_this_run = false;
        state.broken = None;
        state.heartbeat = None;
        state.beat_at = None;
        state.ready_status = None;
        drop(state);
        self.watchdog.reset();
    }

    fn line(&self, line: &str) {
        tracing::debug!("{}: a line on a framed stream passed over: {line}", self.link.label());
    }

    fn bytes(&self, bytes: &[u8]) {
        let mut state = lock(&self.state);
        let frames = match state.decoder.feed(bytes) {
            Ok(frames) => frames,
            Err(error) => {
                state.broken = Some(format!("its output is not the protocol's frames: {error}"));
                drop(state);
                self.link.nudge();
                return;
            }
        };
        let mut messages = Vec::new();
        for frame in frames {
            // a run's first frame is its hello, for the handshake
            if !state.hello_seen {
                state.hello_seen = true;
                state.hello_frame = Some(frame);
                self.changed.notify_all();
                continue;
            }
            messages.push(frame);
        }
        drop(state);
        let spill = self.configure.spill.as_deref();
        for frame in messages {
            match Envelope::from_frame(&frame, spill) {
                Ok(message) => self.route(message),
                Err(error) => {
                    tracing::warn!("{}: a message not read: {error}", self.link.label());
                    if let Some(call) = error.call() {
                        let reply = lock(&self.state).pending.remove(&call);
                        if let Some(reply) = reply {
                            let _ = reply
                                .reply
                                .send(Reply::Lost(format!("its answer did not read: {error}")));
                        }
                    }
                }
            }
        }
    }

    fn handshake(&self) -> Handshake {
        let until = Instant::now() + self.hello_wait;
        let frame = {
            let mut state = lock(&self.state);
            loop {
                if let Some(frame) = state.hello_frame.take() {
                    break frame;
                }
                if self.link.is_ended() || self.link.is_stopping() || Instant::now() >= until {
                    return Handshake::NoAnswer;
                }
                state = self
                    .changed
                    .wait_timeout(state, Duration::from_millis(50))
                    .unwrap_or_else(std::sync::PoisonError::into_inner)
                    .0;
            }
        };
        let (mut hello, agreed) = match read_hello(&frame) {
            Ok(agreed) => agreed,
            Err(error) => {
                let reason = format!(
                    "the ML helper's hello is refused: {error} (a helper of another mr-moqui version; install the one \
                     built with this server)"
                );
                tracing::error!("{}: {reason}", self.link.label());
                let _ = self.send(&Envelope::new(refusal(&error)));
                return Handshake::Refused(reason);
            }
        };
        if self.send(&Envelope::new(Body::Welcome { protocol: agreed })).is_err()
            || self
                .send(&Envelope::new(Body::Configure(self.configure.clone())))
                .is_err()
        {
            return Handshake::NoAnswer;
        }
        if says_ready_status(agreed) {
            // its engine started (an integrated GPU's probe with it): its devices as auto weighs them
            match self.ready_status(Instant::now() + self.hello_wait) {
                Some(status) => take_weighed(&mut hello, &status),
                None => return Handshake::NoAnswer,
            }
        }
        let devices: Vec<String> = hello.devices.iter().map(|device| device.kind.name()).collect();
        tracing::info!(
            "{}: ready (version {}, revision {}, {} engine, built with {}, devices {})",
            self.link.label(),
            hello.version,
            hello.revision.as_deref().unwrap_or("unknown"),
            hello.engine.as_str(),
            hello.built_with.join(", "),
            devices.join(", ")
        );
        if let Some(difference) = build_difference(&hello, SERVER_VERSION, moqui_core::build_info::git_revision()) {
            warn_build_once(self.link.label(), &hello, &difference);
        }
        let mut state = lock(&self.state);
        state.hello = Some(hello);
        state.ready = true;
        state.ready_this_run = true;
        state.paced = paces_chunks(agreed);
        state.unavailable = None;
        drop(state);
        self.changed.notify_all();
        Handshake::Ready
    }

    fn hung(&self) -> Option<String> {
        if let Some(broken) = lock(&self.state).broken.clone() {
            return Some(broken);
        }
        self.watchdog.hung()
    }

    /// The heartbeat: a status asked every [`HEARTBEAT`]; one still unanswered by the next counts as no answer.
    fn tick(&self) {
        let mut state = lock(&self.state);
        if !state.ready || state.beat_at.is_some_and(|at| at.elapsed() < HEARTBEAT) {
            return;
        }
        if state.heartbeat.take().is_some() && self.watchdog.no_answer() {
            drop(state);
            self.link.nudge();
            return;
        }
        let call = self.next_call();
        state.heartbeat = Some((call, Instant::now()));
        state.beat_at = Some(Instant::now());
        drop(state);
        let _ = self.send_ready(&Envelope::of_call(call, Body::AskStatus), None);
    }

    /// The helper ended: every call in flight answers closed, with its last log lines, and its sessions are closed.
    fn lost(&self) {
        let why = format!("the ML helper ended during the call{}", tail(&self.link.log_tail()));
        let mut state = lock(&self.state);
        // under the lock every session's message is checked under (`Wire::send_ready`)
        self.generation.fetch_add(1, Ordering::SeqCst);
        state.ready = false;
        state.hello_frame = None;
        state.owed.clear();
        let pending: Vec<Pending> = state.pending.drain().map(|(_, pending)| pending).collect();
        drop(state);
        for pending in pending {
            let _ = pending.reply.send(Reply::Lost(why.clone()));
        }
        self.changed.notify_all();
    }

    fn ended(&self, ended: &Ended) {
        let mut state = lock(&self.state);
        state.ready = false;
        let not_started = match ended {
            Ended::NotInstalled { program } => Some(NotReady {
                why: format!("the ML helper {program} was not found: {}", self.install_hint()),
                kind: Unready::NotFound,
            }),
            Ended::NotSpawned(_) | Ended::NotStarted(_) | Ended::Refused(_) => Some(NotReady {
                why: ended.reason(),
                kind: Unready::Unusable,
            }),
            Ended::Killed(_) | Ended::Exited(_) if !state.ready_this_run => Some(NotReady::for_now(format!(
                "the ML helper {}{}",
                ended.reason().trim_start_matches("the helper "),
                tail(&self.link.log_tail())
            ))),
            Ended::Killed(_) | Ended::Exited(_) => None,
        };
        if not_started.is_some() {
            state.unavailable = not_started;
        }
        drop(state);
        self.changed.notify_all();
    }
}

#[cfg(test)]
#[path = "link_tests.rs"]
mod tests;
