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

//! The thread of a model sessions share (its settings' `batches`, [`super::super::engine::batches`]; plans/Qwen4-Local.md
//! S4): every session's generate calls run at once, the script stepping their tokens together. A call is started by the
//! script's `start(model, messages, opts, onToken)` (its prompt run in, a job of the script's own given back), then
//! each step is `step(model, jobs)` over every running call's job, which streams each call's tokens through its own
//! `onToken` and answers, aligned with the jobs, a finished call's result or `null` for one that goes on; a result of
//! `{error}` alone fails that call and no other, where a step that throws fails them all. Calls past
//! `batch` running wait for one to finish; other requests (`info`) run between steps.
//!
//! A call's stop or deadline reaches it alone: its `onToken` answers `false` and the script ends it at the next step
//! (its reply answered as stopped, or past its deadline as interrupted); the script is interrupted only when a step
//! outlasts every call's deadline, or the session is closed. `onToken()` with no token sends nothing and answers the
//! same, so a call still in its prompt (run a piece a step) is ended there. Tokens go to their callers without waiting
//! for room: a slow caller does not hold up the others' steps.

use std::collections::VecDeque;

use super::*;

/// A running call.
struct Job {
    seq: u64,
    reply: Reply,
    /// The script's job.
    job: Value,
    deadline: Instant,
    tokens: Rc<Cell<usize>>,
    stopped: Rc<Cell<bool>>,
    /// Its deadline passed: its `onToken` answers `false`, and its answer is an interruption.
    late: Rc<Cell<bool>>,
    /// The callback's way to the caller, taken away when the call is answered.
    channel: Rc<RefCell<Option<Reply>>>,
}

/// A generate call not started yet.
struct Waiting {
    seq: u64,
    request: Request,
    options: serde_json::Value,
    timeout: Duration,
    reply: Reply,
}

pub(super) fn run(mut session: Loaded, start: &Start, control: &Arc<Control>, inbox: &Receiver<ToWorker>) {
    let model = start.model.clone();
    let mode = start.mode;
    let fail = |kind| SessionError::new(&model, mode, kind);
    let answer = |reply: &Reply, seq: u64, result: Result<Response, ErrorKind>| {
        reply.done(Event::Done(result.map_err(fail)));
        control.forget(seq);
    };
    let gpus: Vec<String> = held_of(&session).gpus.into_iter().map(|gpu| gpu.device).collect();
    let mut active: Vec<Job> = Vec::new();
    let mut waiting: VecDeque<Waiting> = VecDeque::new();
    let mut release = false;
    // what is to go back to a GPU, a part before each step
    let mut back: Option<(String, u64)> = None;
    loop {
        // Messages: waited for when nothing runs (a release once all is done), else those that came.
        let mut messages = Vec::new();
        if active.is_empty() && waiting.is_empty() {
            if release {
                release = false;
                session.stream = None;
                control.start(control.next_seq(), start.load_timeout);
                let fresh = !control.closed()
                    && matches!(
                        catch_unwind(AssertUnwindSafe(|| reset(&mut session, start, control))),
                        Ok(Ok(()))
                    );
                control.finish();
                let _ = session.runtime.run_gc();
                if !fresh {
                    control.mark_dead();
                }
                (start.holds)(held_of(&session));
                (start.released)(fresh);
                if !fresh {
                    return;
                }
                continue;
            }
            if back.is_none() {
                match inbox.recv() {
                    Ok(message) => messages.push(message),
                    Err(_) => return,
                }
            }
        }
        while let Ok(message) = inbox.try_recv() {
            messages.push(message);
        }
        for message in messages {
            match message {
                ToWorker::Release => release = true,
                ToWorker::MakeRoom { device, bytes, done } => {
                    back = None;
                    let _ = done.send(make_room(&session, start, control, &device, bytes));
                    if control.dead() {
                        return end(&mut active, &mut waiting, control, &fail, closed());
                    }
                }
                ToWorker::MoveBack { device, keep } => back = Some((device, keep)),
                ToWorker::Call {
                    seq,
                    request,
                    options,
                    timeout,
                    reply,
                } if matches!(request, Request::Generate { .. }) => waiting.push_back(Waiting {
                    seq,
                    request,
                    options,
                    timeout,
                    reply,
                }),
                ToWorker::Call {
                    seq,
                    request,
                    options,
                    timeout,
                    reply,
                } => {
                    // another request (info, labels): between steps, as a session's call
                    if control.closed() {
                        answer(
                            &reply,
                            seq,
                            Err(ErrorKind::Closed("the session was closed".to_string())),
                        );
                        continue;
                    }
                    control.start(seq, timeout);
                    let outcome = catch_unwind(AssertUnwindSafe(|| {
                        call(&mut session, start, control, request, &options, &reply)
                    }));
                    control.finish();
                    match outcome {
                        Ok(result) => answer(&reply, seq, result),
                        Err(panic) => {
                            let text = panic_text(&panic);
                            answer(&reply, seq, Err(ErrorKind::Panic(text.clone())));
                            return end(&mut active, &mut waiting, control, &fail, ErrorKind::Panic(text));
                        }
                    }
                    if control.dead() {
                        return end(&mut active, &mut waiting, control, &fail, closed());
                    }
                }
            }
        }
        if let Some((device, keep)) = &back {
            if !move_back(&session, start, control, device, *keep) {
                back = None;
            }
            if control.dead() {
                return end(&mut active, &mut waiting, control, &fail, closed());
            }
        }
        // Calls started while there is room.
        while active.len() < start.batch {
            let Some(w) = waiting.pop_front() else { break };
            if control.closed() {
                answer(&w.reply, w.seq, Err(closed()));
                continue;
            }
            if control.stopped_seq(w.seq) {
                let text = "it was stopped before it started".to_string();
                answer(&w.reply, w.seq, Err(ErrorKind::Interrupted(text)));
                continue;
            }
            control.start(w.seq, w.timeout);
            let begun = catch_unwind(AssertUnwindSafe(|| begin(&mut session, control, &w)));
            control.finish();
            match begun {
                Ok(Ok(job)) => active.push(job),
                Ok(Err(kind)) => answer(&w.reply, w.seq, Err(kind)),
                Err(panic) => {
                    let text = panic_text(&panic);
                    answer(&w.reply, w.seq, Err(ErrorKind::Panic(text.clone())));
                    return end(&mut active, &mut waiting, control, &fail, ErrorKind::Panic(text));
                }
            }
            if control.dead() {
                return end(&mut active, &mut waiting, control, &fail, closed());
            }
        }
        if active.is_empty() {
            continue;
        }
        // A prompt's piece lets the speech on its GPUs end first; a call is in its prompt until its first token.
        if active.iter().any(|job| job.tokens.get() == 0) {
            start.speech.give_way(&gpus, GIVE_WAY);
        }
        // A step of every running call; one past its deadline is told to stop, and ends at this step.
        let now = Instant::now();
        for job in &active {
            if now >= job.deadline {
                job.late.set(true);
            }
        }
        let limit = active
            .iter()
            .map(|j| j.deadline.saturating_duration_since(now))
            .max()
            .unwrap_or_default()
            .max(start.load_timeout.min(Duration::from_secs(60)));
        control.start(control.next_seq(), limit);
        let outcome = catch_unwind(AssertUnwindSafe(|| step(&mut session, control, &active)));
        control.finish();
        match outcome {
            Ok(Ok(results)) => {
                let mut going = Vec::with_capacity(active.len());
                for (job, result) in active.drain(..).zip(results) {
                    match result {
                        None => going.push(job),
                        Some(result) => {
                            job.channel.borrow_mut().take();
                            let response = if job.late.get() {
                                Err(ErrorKind::Interrupted("the call's deadline passed".to_string()))
                            } else if let Some(error) = failed_alone(&result) {
                                Err(ErrorKind::Script(error))
                            } else {
                                Ok(Response::Generated {
                                    tokens: job.tokens.get(),
                                    stopped: job.stopped.get(),
                                    result,
                                })
                            };
                            answer(&job.reply, job.seq, response);
                        }
                    }
                }
                active = going;
            }
            Ok(Err(kind)) => {
                // the step failed: every running call with it
                for job in active.drain(..) {
                    job.channel.borrow_mut().take();
                    answer(&job.reply, job.seq, Err(kind.clone()));
                }
                if control.dead() {
                    return end(&mut active, &mut waiting, control, &fail, closed());
                }
            }
            Err(panic) => {
                let text = panic_text(&panic);
                (start.logger)(LogLevel::Error, &format!("model '{model}' ({mode}) panicked: {text}"));
                return end(&mut active, &mut waiting, control, &fail, ErrorKind::Panic(text));
            }
        }
    }
}

fn closed() -> ErrorKind {
    ErrorKind::Closed("the session was closed".to_string())
}

/// The session is over (a panic, a poisoned runtime): every call answered with `kind`.
fn end(
    active: &mut Vec<Job>,
    waiting: &mut VecDeque<Waiting>,
    control: &Control,
    fail: &dyn Fn(ErrorKind) -> SessionError,
    kind: ErrorKind,
) {
    control.mark_dead();
    for job in active.drain(..) {
        job.reply.done(Event::Done(Err(fail(kind.clone()))));
        control.forget(job.seq);
    }
    for w in waiting.drain(..) {
        w.reply.done(Event::Done(Err(fail(kind.clone()))));
        control.forget(w.seq);
    }
}

/// The script's `start(model, messages, opts, onToken)` for a waiting call: its job.
fn begin(session: &mut Loaded, control: &Arc<Control>, w: &Waiting) -> Result<Job, ErrorKind> {
    let mut cx = session.context.clone();
    let contract = |text: String| ErrorKind::Contract(text);
    let callable = function(&mut cx, &session.script, "start").map_err(contract)?;
    let mut args =
        arguments(&mut cx, &w.request, &w.options, session.model.clone(), Some(w.timeout)).map_err(contract)?;
    let tokens = Rc::new(Cell::new(0usize));
    let stopped = Rc::new(Cell::new(false));
    let late = Rc::new(Cell::new(false));
    let channel = Rc::new(RefCell::new(Some(w.reply.clone())));
    args.push(job_callback(&mut cx, w.seq, &channel, control, &tokens, &stopped, &late).map_err(contract)?);
    let value = cx
        .call(&callable, Value::Object(session.script.clone()), &args)
        .and_then(|v| settle(&session.runtime, &mut cx, v))
        .map_err(|e| script_error(&mut cx, control, e))?;
    Ok(Job {
        seq: w.seq,
        reply: w.reply.clone(),
        job: value,
        deadline: Instant::now() + w.timeout,
        tokens,
        stopped,
        late,
        channel,
    })
}

/// The error of a call the script ended by itself (`{error}`).
fn failed_alone(result: &serde_json::Value) -> Option<String> {
    let only = result.as_object().filter(|result| result.len() == 1)?;
    only.get("error")?.as_str().map(str::to_string)
}

/// The script's `step(model, jobs)`: each job's result, or `None` for one that goes on.
fn step(
    session: &mut Loaded,
    control: &Arc<Control>,
    active: &[Job],
) -> Result<Vec<Option<serde_json::Value>>, ErrorKind> {
    let mut cx = session.context.clone();
    let contract = |text: String| ErrorKind::Contract(text);
    let callable = function(&mut cx, &session.script, "step").map_err(contract)?;
    let jobs = cx
        .new_array_from_values(active.iter().map(|j| j.job.clone()).collect())
        .map_err(|e| script_error(&mut cx, control, e))?;
    let value = cx
        .call(
            &callable,
            Value::Object(session.script.clone()),
            &[session.model.clone(), Value::Object(jobs)],
        )
        .and_then(|v| settle(&session.runtime, &mut cx, v))
        .map_err(|e| script_error(&mut cx, control, e))?;
    let shape = |text: String| ErrorKind::Contract(format!("'step' returned {text}"));
    let items = js_array(&mut cx, &value).map_err(shape)?;
    if items.len() != active.len() {
        return Err(shape(format!("{} results for {} jobs", items.len(), active.len())));
    }
    let mut results = Vec::with_capacity(items.len());
    for item in &items {
        results.push(match item {
            Value::Null | Value::Undefined => None,
            other => Some(js_to_json(&mut cx, other).map_err(shape)?),
        });
    }
    Ok(results)
}

/// A call's `onToken(token)`: each token a chunk to its caller, sent without waiting for room; `false` once the call
/// was stopped, its caller went away, its deadline passed, or it was answered. With no token it sends nothing (a call
/// asking whether it goes on).
fn job_callback(
    cx: &mut Context,
    seq: u64,
    channel: &Rc<RefCell<Option<Reply>>>,
    control: &Arc<Control>,
    tokens: &Rc<Cell<usize>>,
    stopped: &Rc<Cell<bool>>,
    late: &Rc<Cell<bool>>,
) -> Result<Value, String> {
    let channel = Rc::clone(channel);
    let tokens = Rc::clone(tokens);
    let stopped = Rc::clone(stopped);
    let late = Rc::clone(late);
    let control = Arc::clone(control);
    let callback = cx
        .new_function(
            FunctionOptions::new("onToken").length(1),
            move |scope: &mut Scope<'_>| {
                if channel.borrow().is_none() || late.get() {
                    return Ok(Value::Bool(false));
                }
                if stopped.get() || control.stopped_seq(seq) || control.closed() {
                    stopped.set(true);
                    return Ok(Value::Bool(false));
                }
                let token = scope.arg(0);
                if matches!(token, Value::Undefined) {
                    return Ok(Value::Bool(true));
                }
                let token = js_to_json(scope, &token).map_err(|e| type_error(scope, &format!("onToken: {e}")))?;
                tokens.set(tokens.get() + 1);
                let reply = channel.borrow().clone();
                let sent = reply.map_or(Sent::Gone, |reply| reply.chunk(Chunk::Token { token }, || true));
                if sent == Sent::Gone {
                    stopped.set(true);
                    return Ok(Value::Bool(false));
                }
                Ok(Value::Bool(true))
            },
        )
        .map_err(|e| e.to_string())?;
    Ok(Value::Object(callback.into_object()))
}
