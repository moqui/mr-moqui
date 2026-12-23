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

//! The drains of long jobs, none of which runs on a service worker: the exports (plans/archive/Media.md
//! §2.4; docs/interfaces/Call-Recording.md, Export and playback), which can take as long as their recording and more,
//! the transcripts (plans/archive/Machine-Learning.md §2.9), which take each leg's track of a recording
//! (`transcribe#Recording`) or the sound of a file in Files (`transcribe#File`) through speech to text, and the videos a
//! model makes (`request#Video`; docs/ai/Built-In-Models.md, "Making videos"). Each drain is one
//! thread of this process, started when a job is asked for (`drain#RecordingExports`, `drain#RecordingTranscripts`,
//! `drain#FileTranscripts`, `drain#Videos`) and ending when none is waiting; it claims the waiting jobs oldest first (its claim service
//! locks the row, so two servers never take the same one) and runs each on a framework thread of its own as its
//! requester, at most its workers at once (`media@workers` for the exports, as many as there are helpers;
//! `calls/transcript@workers` for the recordings' transcripts, and as many again for the files'; one for the videos). A job that found its
//! resources busy goes back to waiting and the
//! drain tries again a little later. The same file in a build without the `media` feature, where no export is ever asked
//! for (export#Recording refuses `notAvailable`) but transcripts are.

use std::collections::BTreeMap;
use std::sync::{Arc, Condvar, Mutex, MutexGuard, PoisonError, Weak};
use std::time::{Duration, Instant};

use moqui_core::context::{framework_thread, ExecutionContextFactory};
use moqui_core::service::call::{sync_with_owned, CallOptions};
use moqui_lib::object::{to_plain_string, Value};

/// How long the drain sleeps between looks while exports run (a woken drain looks at once).
const IDLE_WAIT: Duration = Duration::from_secs(15);
/// How long it waits before claiming again after an export found every helper busy.
const BUSY_BACKOFF: Duration = Duration::from_secs(30);

struct State {
    /// The drain's thread runs.
    thread: bool,
    /// Exports running.
    active: usize,
    /// Woken since it last looked.
    woken: bool,
    /// No claim before this (an export found the helpers busy).
    backoff_until: Option<Instant>,
}

struct Drain {
    state: Mutex<State>,
    changed: Condvar,
}

impl Drain {
    const fn new() -> Self {
        Drain {
            state: Mutex::new(State {
                thread: false,
                active: 0,
                woken: false,
                backoff_until: None,
            }),
            changed: Condvar::new(),
        }
    }
}

/// One kind of job: its services, the parameter naming a job, its threads' names and how many run at once.
pub(crate) struct Kind {
    /// What the log calls a job of it.
    label: &'static str,
    /// The drain's thread, and each job's.
    thread: &'static str,
    job_thread: &'static str,
    /// Claims the oldest waiting job: answers the job's id (`id`) and its requester's `username`, or nothing.
    claim: &'static str,
    /// Runs a claimed job, given its id; answers `requeue` true when it found its resources busy.
    run: &'static str,
    id: &'static str,
    workers: fn() -> usize,
    drain: Drain,
}

/// The call recordings' exports (CallRecordingServices `claim#RecordingExport`, `run#RecordingExport`).
pub(crate) static EXPORTS: Kind = Kind {
    label: "Call recording export",
    thread: "moqui-recording-exports",
    job_thread: "moqui-recording-export",
    claim: "org.moqui.call.CallRecordingServices.claim#RecordingExport",
    run: "org.moqui.call.CallRecordingServices.run#RecordingExport",
    id: "callRecordingExportId",
    workers: export_workers,
    drain: Drain::new(),
};

/// The call recordings' transcripts (CallTranscriptServices `claim#RecordingTranscript`, `run#RecordingTranscript`).
pub(crate) static TRANSCRIPTS: Kind = Kind {
    label: "Call recording transcript",
    thread: "moqui-recording-transcripts",
    job_thread: "moqui-recording-transcript",
    claim: "org.moqui.call.CallTranscriptServices.claim#RecordingTranscript",
    run: "org.moqui.call.CallTranscriptServices.run#RecordingTranscript",
    id: "callRecordingId",
    workers: transcript_workers,
    drain: Drain::new(),
};

/// The files' transcripts (CallTranscriptServices `claim#FileTranscript`, `run#FileTranscript`).
pub(crate) static FILE_TRANSCRIPTS: Kind = Kind {
    label: "File transcript",
    thread: "moqui-file-transcripts",
    job_thread: "moqui-file-transcript",
    claim: "org.moqui.call.CallTranscriptServices.claim#FileTranscript",
    run: "org.moqui.call.CallTranscriptServices.run#FileTranscript",
    id: "fileTranscriptId",
    workers: transcript_workers,
    drain: Drain::new(),
};

/// The videos a model makes (VideoServices `claim#Video`, `run#Video`): one at a time, as they are made on one GPU.
static VIDEOS: Kind = Kind {
    label: "Video",
    thread: "moqui-videos",
    job_thread: "moqui-video",
    claim: "org.moqui.agent.VideoServices.claim#Video",
    run: "org.moqui.agent.VideoServices.run#Video",
    id: "llmVideoId",
    workers: || 1,
    drain: Drain::new(),
};

fn lock(mutex: &Mutex<State>) -> MutexGuard<'_, State> {
    mutex.lock().unwrap_or_else(PoisonError::into_inner)
}

/// The exports run at once: `media@workers`, the helpers there are.
fn export_workers() -> usize {
    moqui_core::context::conf_env::setting("media@workers")
        .trim()
        .parse::<usize>()
        .unwrap_or(2)
        .clamp(1, 64)
}

/// The transcripts made at once, of recordings and of files each: `calls/transcript@workers`.
fn transcript_workers() -> usize {
    moqui_core::context::conf_env::setting("calls/transcript@workers")
        .trim()
        .parse::<usize>()
        .unwrap_or(1)
        .clamp(1, 16)
}

/// Wakes the exports' drain ([`wake_kind`]).
pub(crate) fn wake(factory: &Arc<ExecutionContextFactory>) {
    wake_kind(&EXPORTS, factory);
}

/// Wakes the videos' drain ([`wake_kind`]).
pub(crate) fn wake_videos(factory: &Arc<ExecutionContextFactory>) {
    wake_kind(&VIDEOS, factory);
}

/// Wakes the transcripts' drain ([`wake_kind`]).
pub(crate) fn wake_transcripts(factory: &Arc<ExecutionContextFactory>) {
    wake_kind(&TRANSCRIPTS, factory);
}

/// Wakes the files' transcripts' drain ([`wake_kind`]).
pub(crate) fn wake_file_transcripts(factory: &Arc<ExecutionContextFactory>) {
    wake_kind(&FILE_TRANSCRIPTS, factory);
}

/// Wakes a drain: it looks for waiting jobs at once, its thread started when it is not running.
pub(crate) fn wake_kind(kind: &'static Kind, factory: &Arc<ExecutionContextFactory>) {
    let drain = &kind.drain;
    let mut state = lock(&drain.state);
    state.woken = true;
    drain.changed.notify_all();
    if state.thread {
        return;
    }
    state.thread = true;
    drop(state);
    let weak = Arc::downgrade(factory);
    let spawned = std::thread::Builder::new()
        .name(kind.thread.to_string())
        .spawn(framework_thread(move || run(kind, &weak)));
    if let Err(error) = spawned {
        lock(&drain.state).thread = false;
        tracing::error!("{} jobs wait: no thread for their drain: {error}", kind.label);
    }
}

fn options() -> CallOptions {
    CallOptions {
        disable_authz: true,
        ..CallOptions::default()
    }
}

fn text(answer: &BTreeMap<String, Value>, key: &str) -> String {
    answer.get(key).map(to_plain_string).unwrap_or_default()
}

/// The next waiting job claimed for this drain: its id and its requester's username.
fn claim(kind: &'static Kind, factory: &Arc<ExecutionContextFactory>) -> Option<(String, String)> {
    let context = factory.new_context();
    let _entered = context.enter();
    match sync_with_owned(kind.claim, BTreeMap::new(), &options()) {
        Ok(answer) => {
            let id = text(&answer, kind.id);
            (!id.is_empty()).then(|| (id, text(&answer, "username")))
        }
        Err(error) => {
            tracing::error!("The drain of {} jobs could not claim one: {error}", kind.label);
            None
        }
    }
}

/// Runs a claimed job on a framework thread of its own, as its requester.
fn start(kind: &'static Kind, factory: &Arc<ExecutionContextFactory>, id: String, username: String) {
    let factory = Arc::clone(factory);
    let run_id = id.clone();
    let spawned = std::thread::Builder::new()
        .name(kind.job_thread.to_string())
        .spawn(framework_thread(move || {
            let requeued = {
                let context = factory.new_context();
                let _entered = context.enter();
                if !username.is_empty() {
                    if let Err(error) = moqui_core::user::internal_login_user(&username) {
                        tracing::warn!("{} {run_id} runs with no user: {error}", kind.label);
                    }
                }
                let parameters = BTreeMap::from([(kind.id.to_string(), Value::string(&run_id))]);
                match sync_with_owned(kind.run, parameters, &options()) {
                    Ok(answer) => matches!(answer.get("requeue"), Some(Value::Bool(true))),
                    Err(error) => {
                        tracing::error!("{} {run_id} failed: {error}", kind.label);
                        false
                    }
                }
            };
            ended(kind, requeued);
        }));
    if let Err(error) = spawned {
        tracing::error!("{} {id} waits: no thread to run it: {error}", kind.label);
        ended(kind, true);
    }
}

/// A job ended: room for the next, after a while when its resources were busy.
fn ended(kind: &'static Kind, requeued: bool) {
    let drain = &kind.drain;
    let mut state = lock(&drain.state);
    state.active = state.active.saturating_sub(1);
    if requeued {
        state.backoff_until = Some(Instant::now() + BUSY_BACKOFF);
    }
    drain.changed.notify_all();
}

/// The drain's loop: claims while there is room, then sleeps until woken, a job ends, or a while passes; ends when
/// nothing runs, nothing waits and no one woke it.
fn run(kind: &'static Kind, factory: &Weak<ExecutionContextFactory>) {
    let drain = &kind.drain;
    let workers = kind.workers;
    loop {
        let Some(strong) = factory.upgrade() else {
            lock(&drain.state).thread = false;
            return;
        };
        let mut claimed_all = true;
        loop {
            {
                let state = lock(&drain.state);
                let backing_off = state.backoff_until.is_some_and(|until| Instant::now() < until);
                if state.active >= workers() || backing_off {
                    claimed_all = !backing_off && state.active >= workers();
                    break;
                }
            }
            let Some((id, username)) = claim(kind, &strong) else {
                break;
            };
            lock(&drain.state).active += 1;
            start(kind, &strong, id, username);
        }
        drop(strong);
        let mut state = lock(&drain.state);
        if state.backoff_until.is_some_and(|until| Instant::now() >= until) {
            state.backoff_until = None;
        }
        if state.active == 0 && !state.woken && state.backoff_until.is_none() && claimed_all {
            state.thread = false;
            return;
        }
        state.woken = false;
        let wait = state
            .backoff_until
            .map_or(IDLE_WAIT, |until| until.saturating_duration_since(Instant::now()))
            .max(Duration::from_millis(50));
        drop(
            drain
                .changed
                .wait_timeout(state, wait)
                .unwrap_or_else(PoisonError::into_inner),
        );
    }
}
