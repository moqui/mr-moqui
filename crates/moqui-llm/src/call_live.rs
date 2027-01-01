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

//! Talking with Assist in a call (docs/ai/Assist.md, "Talking in a call"): the call's side of the live conversation that the
//! speech worker of Assist's leg holds (`moqui-host`'s `rtc/worker/talking.rs`; [`crate::assist::live`]).
//!
//! - **The name opens it.** What a director says to their own assistant by its name ([`crate::call_assist::decide`]) does not
//!   start a run here: it opens a conversation with their leg ([`open`]). The worker then hears that leg alone, so whoever
//!   asks in it is known, and needs no name until it has been quiet for `calls/assist@follow-seconds`.
//! - **What they ask** comes back through `hear#CallAssist` with `askKind` ([`ask`]): that leg must still be a director's.
//!   It is the director's own run, as a request by name is. A correction (`interrupt`) stops the runs asked for before by that
//!   leg and starts the new one, and `cancel` only stops them. A plain "stop" that the captions hear from them stops them too
//!   ([`stop_heard`]), as a small model does not always ask for it.
//! - **The answer** is told to the worker, whole and shortened ([`follow`]), whose voice says it in its own words, or the
//!   worker does as it is when the conversation is over by then (`say`). Where a run waits on its director it is told so, and
//!   that Assist looks at a shared screen is always said aloud.

use std::collections::HashMap;
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

use moqui_core::context::ExecutionContextFactory;
use moqui_core::entity::EntityFacade;
use moqui_lib::error::Error;
use moqui_lib::sync::lock;
use serde_json::{json, Value as Json};

use crate::assist::live::Answer;
use crate::call_assist::{send_leg, Request};
use crate::name;
use crate::run::{self, quietly};

/// How long a run is given to stop before the one in its place begins.
const STOP_WAIT: Duration = Duration::from_secs(5);
/// The longest a run's answer is waited for: past it the answer is in the chat only.
const FOLLOW_FOR: Duration = Duration::from_secs(600);

/// The director's name for their assistant opens a conversation with their leg on the call's Assist leg. `text` is what they
/// said after the name, which the worker asks for itself when no conversation can be held.
pub(crate) fn open(facade: &EntityFacade, request: &Request) {
    let speaker = quietly(|| crate::chat::display_name(facade, &request.user));
    send_leg(
        &request.agent_leg,
        &json!({"type": "live.open", "leg": request.leg, "name": request.name, "speaker": speaker, "text": request.text}),
    );
}

/// What the director of `request` asked in the conversation: `kind` is `task`, `interrupt` or `cancel`. Out: the run.
///
/// # Errors
///
/// The run cannot start or stop. The voice was told that it did not work.
pub(crate) fn ask(
    factory: &Arc<ExecutionContextFactory>,
    facade: &EntityFacade,
    request: &Request,
    kind: &str,
) -> Result<Option<String>, Error> {
    let asked = (|| {
        let stopped = match kind {
            "cancel" | "interrupt" => stop(factory, request)?,
            _ => 0,
        };
        if kind == "cancel" {
            let text = if stopped > 0 {
                "It was stopped."
            } else {
                "Nothing was running."
            };
            tell(request, &format!("result done\n{text}"), true);
            return Ok(None);
        }
        let run_id = crate::call_assist::start(factory, facade, request)?;
        if run_id.is_none() {
            tell(request, "result failed\nThe user may not use the agents here.", true);
        }
        Ok(run_id)
    })();
    if asked.is_err() {
        tell(request, "result failed\nThe request could not be started.", true);
    }
    asked
}

/// Stops what the director of `request` asked for when `said` is nothing but a stop: whether anything was stopped.
///
/// # Errors
///
/// The run cannot be read or stopped.
pub(crate) fn stop_heard(factory: &Arc<ExecutionContextFactory>, request: &Request, said: &str) -> Result<bool, Error> {
    let stopped = name::is_stop(said) && stop(factory, request)? > 0;
    if stopped {
        tell(request, "result stopped\nThe user stopped it.", true);
    }
    Ok(stopped)
}

/// That what a leg asked for is not done, as it directs Assist no more: `reason` is [`crate::call_assist::Heard::Ignored`]'s.
pub(crate) fn refuse(agent_leg: &str, leg: &str, reason: &str) {
    tracing::info!("a request of leg {leg} in a live conversation was not taken: {reason}");
    let request = Request {
        leg: leg.to_string(),
        agent_leg: agent_leg.to_string(),
        ..Request::default()
    };
    tell(&request, "result failed\nThis person may not ask here now.", true);
}

/// Tells the worker of a request's run: `text` for the voice, and what is said when the conversation is over.
fn tell(request: &Request, text: &str, over: bool) {
    send_leg(
        &request.agent_leg,
        &json!({"type": "live.told", "leg": request.leg, "text": text, "say": said_plainly(text), "over": over}),
    );
}

/// What is said of `text`, which is written for the voice, with no voice to put it in words.
fn said_plainly(text: &str) -> &str {
    match text.split_once('\n') {
        Some(("progress", _)) => crate::call_assist::ON_SCREEN,
        Some((_, rest)) => rest,
        None => text,
    }
}

/// The runs asked for in live conversations and not over: by the Assist leg and the director's.
type Runs = HashMap<(String, String), Vec<String>>;
static RUNS: Mutex<Option<Runs>> = Mutex::new(None);

fn key(request: &Request) -> (String, String) {
    (request.agent_leg.clone(), request.leg.clone())
}

/// Stops the runs the director's leg asked for: how many. Their ends are not told, as who stopped them knows.
fn stop(factory: &Arc<ExecutionContextFactory>, request: &Request) -> Result<usize, Error> {
    let runs = lock(&RUNS)
        .as_mut()
        .and_then(|runs| runs.remove(&key(request)))
        .unwrap_or_default();
    let mut stopped = 0;
    for run_id in runs {
        if !run::cancel_run(factory, &run_id, Some(&request.user))?.is_terminal() {
            run::wait_for(factory, &run_id, STOP_WAIT)?;
        }
        stopped += 1;
    }
    Ok(stopped)
}

/// Follows run `run_id` from event `after` on a thread of its own and tells the worker how it goes. One that is followed for
/// the leg already is not followed twice: a request given to it is answered with it.
pub(crate) fn follow(factory: &Arc<ExecutionContextFactory>, run_id: &str, after: i64, request: &Request) {
    {
        let mut runs = lock(&RUNS);
        let runs = runs.get_or_insert_with(HashMap::new).entry(key(request)).or_default();
        if runs.iter().any(|run| run == run_id) {
            return;
        }
        runs.push(run_id.to_string());
    }
    let followed = Followed {
        key: key(request),
        run_id: run_id.to_string(),
    };
    let (factory, request) = (Arc::clone(factory), request.clone());
    let work = move || {
        let context = factory.new_context();
        let _entered = context.enter();
        let _authz = context.disable_authz();
        let run_id = followed.run_id.clone();
        let mut teller = Teller {
            factory: Arc::clone(&factory),
            request,
            answer: Answer::default(),
            until: Instant::now() + FOLLOW_FOR,
            followed: Some(followed),
        };
        if let Err(error) = run::stream::replay_then_follow(&factory, &run_id, after, &mut teller) {
            tracing::error!("Assist in a call: the answer of run {run_id} could not be followed: {error}");
            tell(
                &teller.request,
                "result failed\nThe answer is in the chat of the call.",
                true,
            );
        }
    };
    let spawned = std::thread::Builder::new()
        .name("moqui-call-assist-answer".to_string())
        .spawn(moqui_core::context::framework_thread(work));
    if let Err(error) = spawned {
        tracing::error!("Assist in a call: the answer of run {run_id} is not told, the thread did not start: {error}");
    }
}

/// A run among [`RUNS`] until its following ends, however it does.
struct Followed {
    key: (String, String),
    run_id: String,
}

impl Followed {
    /// Whether its leg did not stop it.
    fn is_wanted(&self) -> bool {
        let runs = lock(&RUNS);
        let of_leg = runs.as_ref().and_then(|runs| runs.get(&self.key));
        of_leg.is_some_and(|runs| runs.contains(&self.run_id))
    }
}

impl Drop for Followed {
    fn drop(&mut self) {
        if let Some(runs) = lock(&RUNS).as_mut() {
            if let Some(of_leg) = runs.get_mut(&self.key) {
                of_leg.retain(|run| *run != self.run_id);
                if of_leg.is_empty() {
                    runs.remove(&self.key);
                }
            }
        }
    }
}

struct Teller {
    factory: Arc<ExecutionContextFactory>,
    request: Request,
    answer: Answer,
    until: Instant,
    followed: Option<Followed>,
}

impl run::stream::Reader for Teller {
    fn event(
        &mut self,
        _facade: &EntityFacade,
        seq: Option<i64>,
        event_type: &str,
        payload: &Json,
    ) -> Result<run::stream::Flow, Error> {
        if event_type == crate::call_look::REQUEST {
            // everyone in the call hears it, whatever the voice makes of it
            let id = payload["requestId"].as_str().unwrap_or_default();
            send_leg(
                &self.request.agent_leg,
                &json!({"type": "say", "id": format!("look-{id}"), "text": crate::call_assist::LOOKING}),
            );
        }
        let (told, over) = self.answer.hear(event_type, payload);
        let wanted = self.followed.as_ref().is_some_and(Followed::is_wanted);
        if over {
            // before it is told, so that a request which comes at once starts a run of its own
            self.followed = None;
        }
        if let Some(told) = told.filter(|_| wanted) {
            tell(&self.request, &told, over);
        }
        Ok(if over && seq.is_some() {
            run::stream::Flow::End
        } else {
            run::stream::Flow::Next
        })
    }

    fn stopped(&mut self) -> bool {
        Instant::now() >= self.until || self.factory.is_shutting_down()
    }

    fn settled(&mut self, facade: &EntityFacade, run_id: &str) -> Result<bool, Error> {
        Ok(run::load_run(facade, run_id)?.is_none_or(|run| run.state.is_terminal()))
    }
}

#[cfg(test)]
#[path = "call_live_tests.rs"]
mod tests;
