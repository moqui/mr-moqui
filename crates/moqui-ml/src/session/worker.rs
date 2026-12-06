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

//! A session's thread and runtime (plans/Machine-Learning.md §2.1.3, §2.1.4): the runtime is made on the thread, as
//! crates/moqui-core/src/script/standalone.rs makes one (a heap cap, a host whose `interrupt` answers the call's
//! deadline and an unheeded stop), `ec` is installed, the model script evaluated to its object of functions and its
//! `load(weights, conf)` called once. Then each message is a contract call under `catch_unwind`.

use std::cell::Cell;
use std::panic::{catch_unwind, AssertUnwindSafe};
use std::path::PathBuf;
use std::rc::Rc;
use std::sync::atomic::{AtomicBool, AtomicU64, Ordering};
use std::sync::mpsc::{Receiver, Sender};
use std::sync::Arc;
use std::time::{Duration, Instant};

use quickjs_oxide::engine::api::core::{
    CallableRef, Context, FunctionOptions, HeapLimits, Host, Js, ObjectRef, PromiseState, Runtime, RuntimeError,
    RuntimeOptions, Scope, Value,
};

use super::convert::{
    exception_text, f32s_to_js, get, i16s_to_js, js_array, js_f32s, js_to_json, json_to_js, kind_of, string,
    texts_to_js, type_error, Scale,
};
use super::{
    Chunk, Classification, ErrorKind, Event, Mode, Pcm, Request, Response, SessionError, SpeechEvent, Transcript,
};
use crate::js::{self, LogLevel, MlEnv};

/// The stack each session thread is spawned with, declared to the script engine.
pub(super) const STACK: usize = 8 * 1024 * 1024;

const NONE: u64 = u64::MAX;

/// The running call's deadline and stop, shared by the session's handle (any thread) and its runtime's interrupt.
pub(super) struct Control {
    base: Instant,
    deadline_ms: AtomicU64,
    stop_ms: AtomicU64,
    grace: Duration,
    /// The session thread has ended (a failed load, a panic): its slot is not reused.
    dead: AtomicBool,
}

impl Control {
    pub(super) fn new(grace: Duration) -> Control {
        Control {
            base: Instant::now(),
            deadline_ms: AtomicU64::new(NONE),
            stop_ms: AtomicU64::new(NONE),
            grace,
            dead: AtomicBool::new(false),
        }
    }

    fn now_ms(&self) -> u64 {
        u64::try_from(self.base.elapsed().as_millis()).unwrap_or(NONE - 1)
    }

    /// A new call starts with `limit` to run and no stop.
    fn start(&self, limit: Duration) {
        let limit = u64::try_from(limit.as_millis()).unwrap_or(NONE - 1);
        self.stop_ms.store(NONE, Ordering::SeqCst);
        self.deadline_ms
            .store(self.now_ms().saturating_add(limit).min(NONE - 1), Ordering::SeqCst);
    }

    fn finish(&self) {
        self.deadline_ms.store(NONE, Ordering::SeqCst);
    }

    /// Asks the running call to stop: callbacks answer `false` at once, and the script is interrupted if it has not
    /// returned within the grace.
    pub(super) fn stop(&self) {
        let _ = self
            .stop_ms
            .compare_exchange(NONE, self.now_ms(), Ordering::SeqCst, Ordering::SeqCst);
    }

    /// Interrupts the running call now (shutdown, idle unload of a session that is somehow busy).
    pub(super) fn kill(&self) {
        self.deadline_ms.store(0, Ordering::SeqCst);
    }

    pub(super) fn dead(&self) -> bool {
        self.dead.load(Ordering::SeqCst)
    }

    fn mark_dead(&self) {
        self.dead.store(true, Ordering::SeqCst);
    }

    pub(super) fn stopped(&self) -> bool {
        self.stop_ms.load(Ordering::SeqCst) != NONE
    }

    /// Why the script should be interrupted now, if it should.
    fn reason(&self) -> Option<&'static str> {
        let now = self.now_ms();
        if now >= self.deadline_ms.load(Ordering::SeqCst) {
            return Some("the call's deadline passed");
        }
        let stop = self.stop_ms.load(Ordering::SeqCst);
        let grace = u64::try_from(self.grace.as_millis()).unwrap_or(0);
        (stop != NONE && now >= stop.saturating_add(grace)).then_some("it was stopped and did not return")
    }
}

/// The runtime's host: the session's control as its interrupt.
struct SessionHost(Arc<Control>);

impl Host for SessionHost {
    fn interrupt(&mut self) -> bool {
        self.0.reason().is_some()
    }
}

/// What a session thread is told.
pub(super) enum ToWorker {
    Call {
        request: Request,
        options: serde_json::Value,
        timeout: Duration,
        reply: Sender<Event>,
    },
    /// The caller let the session go: drop the stream it had, so the next caller starts clean.
    Release,
}

/// What a session thread needs to start.
pub(super) struct Start {
    pub model: String,
    pub mode: Mode,
    pub script: PathBuf,
    pub settings: serde_json::Value,
    pub dir: PathBuf,
    pub files: Vec<String>,
    pub device: candle_core::Device,
    pub heap_bytes: usize,
    pub load_timeout: Duration,
    pub logger: ScriptLogger,
}

/// Where a session's `ec.logger` writes.
pub(super) type ScriptLogger = Arc<dyn Fn(LogLevel, &str) + Send + Sync>;

/// A session's runtime and the script's objects; the runtime drops last.
struct Loaded {
    context: Context,
    script: ObjectRef,
    model: Value,
    stream: Option<ObjectRef>,
    runtime: Runtime,
}

/// The session thread's body: start, report the load on `loaded`, then serve messages until the channel closes or a
/// panic ends the session.
pub(super) fn run(
    start: Start,
    control: Arc<Control>,
    loaded: Sender<Result<(), SessionError>>,
    inbox: Receiver<ToWorker>,
) {
    quickjs_oxide::engine::api::core::declare_thread_stack(STACK);
    super::pool::lower_priority();
    let model = start.model.clone();
    let mode = start.mode;
    let fail = |kind| SessionError::new(&model, mode, kind);
    control.start(start.load_timeout);
    let made = catch_unwind(AssertUnwindSafe(|| load(&start, &control)));
    control.finish();
    let mut session = match made {
        Ok(Ok(session)) => {
            let _ = loaded.send(Ok(()));
            session
        }
        Ok(Err(kind)) => {
            control.mark_dead();
            let _ = loaded.send(Err(fail(kind)));
            return;
        }
        Err(panic) => {
            control.mark_dead();
            let _ = loaded.send(Err(fail(ErrorKind::Panic(panic_text(&panic)))));
            return;
        }
    };
    drop(loaded);
    while let Ok(message) = inbox.recv() {
        match message {
            ToWorker::Release => {
                session.stream = None;
                let _ = session.runtime.run_gc();
            }
            ToWorker::Call {
                request,
                options,
                timeout,
                reply,
            } => {
                control.start(timeout);
                let outcome = catch_unwind(AssertUnwindSafe(|| {
                    call(&mut session, &start, &control, request, &options, &reply)
                }));
                control.finish();
                match outcome {
                    Ok(result) => {
                        let _ = reply.send(Event::Done(result.map_err(fail)));
                    }
                    Err(panic) => {
                        let text = panic_text(&panic);
                        control.mark_dead();
                        (start.logger)(LogLevel::Error, &format!("model '{model}' ({mode}) panicked: {text}"));
                        let _ = reply.send(Event::Done(Err(fail(ErrorKind::Panic(text)))));
                        // The runtime is poisoned: this session is over.
                        return;
                    }
                }
            }
        }
    }
}

fn panic_text(panic: &Box<dyn std::any::Any + Send>) -> String {
    if let Some(text) = panic.downcast_ref::<&str>() {
        (*text).to_string()
    } else if let Some(text) = panic.downcast_ref::<String>() {
        text.clone()
    } else {
        "a panic in native code".to_string()
    }
}

/// An engine error as a session error's kind: an interrupt as such, a thrown error with its message and stack.
fn script_error(js: &mut impl Js, control: &Control, err: RuntimeError) -> ErrorKind {
    match err {
        RuntimeError::Interrupted => ErrorKind::Interrupted(control.reason().unwrap_or("interrupted").to_string()),
        RuntimeError::Poisoned => ErrorKind::Closed("the runtime is poisoned".to_string()),
        RuntimeError::OutOfMemory => ErrorKind::Script("out of memory: the session's heap cap was reached".to_string()),
        other => ErrorKind::Script(exception_text(js, other)),
    }
}

fn load(start: &Start, control: &Arc<Control>) -> Result<Loaded, ErrorKind> {
    let options = RuntimeOptions {
        heap: HeapLimits {
            max_bytes: start.heap_bytes,
        },
        ..RuntimeOptions::default()
    };
    let runtime = Runtime::with_host(SessionHost(Arc::clone(control)), options);
    let mut context = runtime.context();
    let env = MlEnv {
        root: Some(start.dir.clone()),
        device: start.device.clone(),
        logger: Arc::clone(&start.logger),
    };
    js::install(&mut context, env).map_err(|e| ErrorKind::Load(format!("installing ec: {e}")))?;
    let source = std::fs::read_to_string(&start.script)
        .map_err(|e| ErrorKind::Load(format!("{}: {e}", start.script.display())))?;
    let filename = start.script.display().to_string();
    let value = context
        .eval_with_filename(&source, &filename)
        .map_err(|e| ErrorKind::Load(error_text(&mut context.clone(), control, e)))?;
    let Some(script) = value.as_object().cloned() else {
        return Err(ErrorKind::Load(format!(
            "{filename}: its value is a {}, not an object of functions",
            kind_of(&mut context.clone(), &value)
        )));
    };
    let load =
        function(&mut context.clone(), &script, "load").map_err(|e| ErrorKind::Load(format!("{filename}: {e}")))?;
    let weights = weights_value(&mut context.clone(), start).map_err(ErrorKind::Load)?;
    let conf = json_to_js(&mut context.clone(), &start.settings).map_err(ErrorKind::Load)?;
    let mut cx = context.clone();
    let model = cx
        .call(&load, Value::Object(script.clone()), &[weights, conf])
        .map_err(|e| ErrorKind::Load(error_text(&mut context.clone(), control, e)))?;
    let model =
        settle(&runtime, &mut cx, model).map_err(|e| ErrorKind::Load(error_text(&mut context.clone(), control, e)))?;
    Ok(Loaded {
        context,
        script,
        model,
        stream: None,
        runtime,
    })
}

fn error_text(js: &mut impl Js, control: &Control, err: RuntimeError) -> String {
    match script_error(js, control, err) {
        ErrorKind::Script(text) | ErrorKind::Interrupted(text) | ErrorKind::Closed(text) => text,
        other => format!("{other:?}"),
    }
}

/// `{dir, files: {"<relative path>": "<absolute path>"}}`: the model's directory and its files by the catalog's names,
/// which `ec.ml.load` and `ec.ml.tokenizer` open (only inside `dir`).
fn weights_value(js: &mut impl Js, start: &Start) -> Result<Value, String> {
    let mut files = serde_json::Map::new();
    for file in &start.files {
        files.insert(
            file.clone(),
            serde_json::Value::String(start.dir.join(file).display().to_string()),
        );
    }
    let value = serde_json::json!({
        "dir": start.dir.display().to_string(),
        "files": files,
    });
    json_to_js(js, &value)
}

/// A function of the script object.
fn function(js: &mut impl Js, object: &ObjectRef, name: &str) -> Result<CallableRef, String> {
    let value = get(js, &Value::Object(object.clone()), name)?;
    value
        .as_object()
        .and_then(|o| js.as_callable(o).ok().flatten())
        .ok_or_else(|| format!("the script has no function '{name}'"))
}

/// A promise's value once the jobs ran (a contract function written `async`); any other value as it is.
fn settle(runtime: &Runtime, js: &mut impl Js, value: Value) -> Result<Value, RuntimeError> {
    let Some(object) = value.as_object().cloned() else {
        return Ok(value);
    };
    if js.promise_snapshot(&object)?.is_none() {
        return Ok(value);
    }
    runtime.run_jobs()?;
    let snapshot = js
        .promise_snapshot(&object)?
        .ok_or(RuntimeError::Invariant("a promise stopped being one"))?;
    match snapshot.state() {
        PromiseState::Fulfilled => Ok(snapshot.result().clone()),
        PromiseState::Rejected => Err(RuntimeError::Exception(snapshot.result().clone())),
        PromiseState::Pending => Err(RuntimeError::Exception(js.new_native_error(
            quickjs_oxide::engine::api::core::NativeErrorKind::Type,
            "the promise did not settle",
        )?)),
    }
}

/// The session's open options under a call's own: a shallow merge into an object.
fn merged(options: &serde_json::Value, own: serde_json::Value) -> serde_json::Value {
    let mut out = match options {
        serde_json::Value::Object(map) => map.clone(),
        _ => serde_json::Map::new(),
    };
    if let serde_json::Value::Object(own) = own {
        for (name, value) in own {
            if !value.is_null() {
                out.insert(name, value);
            }
        }
    }
    serde_json::Value::Object(out)
}

fn pcm_to_js(js: &mut impl Js, pcm: &Pcm) -> Result<Value, String> {
    match pcm {
        Pcm::F32(samples) => f32s_to_js(js, samples),
        Pcm::I16(samples) => i16s_to_js(js, samples),
    }
}

/// One contract call.
fn call(
    session: &mut Loaded,
    start: &Start,
    control: &Arc<Control>,
    request: Request,
    options: &serde_json::Value,
    reply: &Sender<Event>,
) -> Result<Response, ErrorKind> {
    if !request.modes().contains(&start.mode) {
        return Err(ErrorKind::Contract(format!(
            "'{}' is not a request of a {} model",
            request.function(),
            start.mode
        )));
    }
    let mut cx = session.context.clone();
    let contract = |text: String| ErrorKind::Contract(text);
    let model = session.model.clone();
    let script = session.script.clone();
    // The call itself: the function, `this`, and its arguments made here; the result read below.
    let (callable, this, args): (CallableRef, Value, Vec<Value>) = match &request {
        Request::Push { .. } | Request::Finish => {
            let Some(stream) = session.stream.clone() else {
                return Err(contract(format!(
                    "'{}' with no stream open: send OpenStream first",
                    request.function()
                )));
            };
            let callable = function(&mut cx, &stream, request.function()).map_err(contract)?;
            let args = match &request {
                Request::Push { pcm } => vec![pcm_to_js(&mut cx, pcm).map_err(contract)?],
                _ => Vec::new(),
            };
            (callable, Value::Object(stream), args)
        }
        _ => {
            let callable = function(&mut cx, &script, request.function()).map_err(contract)?;
            let args = arguments(&mut cx, &request, options, model).map_err(contract)?;
            (callable, Value::Object(script), args)
        }
    };
    let frames = Rc::new(Cell::new(0usize));
    let stopped = Rc::new(Cell::new(false));
    let mut args = args;
    if matches!(request, Request::Speak { .. } | Request::Generate { .. }) {
        let callback = stream_callback(&mut cx, &request, reply, control, &frames, &stopped).map_err(contract)?;
        args.push(callback);
    }
    let result = cx
        .call(&callable, this, &args)
        .and_then(|value| settle(&session.runtime, &mut cx, value))
        .map_err(|e| script_error(&mut cx, control, e))?;
    let name = request.function();
    let shape = |text: String| ErrorKind::Contract(format!("'{name}' returned {text}"));
    Ok(match request {
        Request::Embed { texts, .. } => {
            let items = js_array(&mut cx, &result).map_err(shape)?;
            if items.len() != texts.len() {
                return Err(shape(format!("{} vectors for {} texts", items.len(), texts.len())));
            }
            let mut vectors = Vec::with_capacity(items.len());
            for item in &items {
                vectors.push(js_f32s(&mut cx, item, Scale::Numeric).map_err(shape)?);
            }
            Response::Embeddings(vectors)
        }
        Request::Classify { labels, .. } => {
            let json = js_to_json(&mut cx, &result).map_err(shape)?;
            Response::Classification(classification(json, &labels).map_err(shape)?)
        }
        Request::Labels => {
            let json = js_to_json(&mut cx, &result).map_err(shape)?;
            let labels = json
                .as_array()
                .map(|items| items.iter().filter_map(|i| i.as_str().map(str::to_string)).collect())
                .ok_or_else(|| shape("no array of labels".to_string()))?;
            Response::Labels(labels)
        }
        Request::Transcribe { .. } | Request::Finish => {
            if matches!(request, Request::Finish) {
                session.stream = None;
            }
            Response::Transcript(transcript(&mut cx, &result).map_err(shape)?)
        }
        Request::OpenStream { .. } => {
            let stream = result
                .as_object()
                .cloned()
                .ok_or_else(|| shape("no stream object".to_string()))?;
            function(&mut cx, &stream, "push").map_err(shape)?;
            session.stream = Some(stream);
            Response::StreamOpened
        }
        Request::Push { .. } if start.mode == Mode::Vad => {
            let json = js_to_json(&mut cx, &result).map_err(shape)?;
            let events: Vec<SpeechEvent> =
                serde_json::from_value(if json.is_null() { serde_json::json!([]) } else { json })
                    .map_err(|e| shape(format!("no list of speech spans: {e}")))?;
            Response::Speech(events)
        }
        Request::Push { .. } => Response::Transcript(transcript(&mut cx, &result).map_err(shape)?),
        Request::Voices => {
            let json = js_to_json(&mut cx, &result).map_err(shape)?;
            let voices = json
                .as_array()
                .cloned()
                .ok_or_else(|| shape("no array of voices".to_string()))?;
            Response::Voices(voices)
        }
        Request::Speak { .. } => Response::Spoken {
            frames: frames.get(),
            stopped: stopped.get(),
        },
        Request::Info => Response::Info(js_to_json(&mut cx, &result).map_err(shape)?),
        Request::Generate { .. } => Response::Generated {
            tokens: frames.get(),
            stopped: stopped.get(),
            result: js_to_json(&mut cx, &result).map_err(shape)?,
        },
    })
}

/// The arguments after which a contract function is called on the script object (the stream callback is added by
/// the caller).
fn arguments(
    cx: &mut Context,
    request: &Request,
    options: &serde_json::Value,
    model: Value,
) -> Result<Vec<Value>, String> {
    let opts = |cx: &mut Context, own: serde_json::Value| json_to_js(cx, &merged(options, own));
    Ok(match request {
        Request::Embed { texts, kind } => vec![
            model,
            texts_to_js(cx, texts)?,
            opts(cx, serde_json::json!({"kind": kind.name()}))?,
        ],
        Request::Classify { text, labels, schema } => vec![
            model,
            string(cx, text)?,
            opts(
                cx,
                serde_json::json!({"labels": labels, "schema": schema.clone().unwrap_or(serde_json::Value::Null)}),
            )?,
        ],
        Request::Transcribe {
            pcm,
            language,
            timestamps,
        } => vec![
            model,
            pcm_to_js(cx, pcm)?,
            opts(cx, serde_json::json!({"language": language, "timestamps": timestamps}))?,
        ],
        Request::OpenStream { options: own } => vec![model, opts(cx, own.clone())?],
        Request::Speak { text, voice, rate } => vec![
            model,
            string(cx, text)?,
            opts(cx, serde_json::json!({"voice": voice, "rate": rate}))?,
        ],
        Request::Generate { messages, options: own } => {
            vec![model, json_to_js(cx, messages)?, opts(cx, own.clone())?]
        }
        Request::Labels | Request::Voices | Request::Info => vec![model],
        Request::Push { .. } | Request::Finish => Vec::new(),
    })
}

/// `onFrame(pcm24k, timings)` or `onToken(token)`: each call sends a chunk on the request's channel and answers
/// `false` (stop the loop) once the caller asked to stop or went away.
fn stream_callback(
    cx: &mut Context,
    request: &Request,
    reply: &Sender<Event>,
    control: &Arc<Control>,
    count: &Rc<Cell<usize>>,
    stopped: &Rc<Cell<bool>>,
) -> Result<Value, String> {
    let speak = matches!(request, Request::Speak { .. });
    let reply = reply.clone();
    let count = Rc::clone(count);
    let stopped = Rc::clone(stopped);
    let control = Arc::clone(control);
    let name = if speak { "onFrame" } else { "onToken" };
    let callback = cx
        .new_function(
            FunctionOptions::new(name).length(if speak { 2 } else { 1 }),
            move |scope: &mut Scope<'_>| {
                if stopped.get() || control.stopped() {
                    stopped.set(true);
                    return Ok(Value::Bool(false));
                }
                let chunk = if speak {
                    let pcm = scope.arg(0);
                    let timings = scope.arg(1);
                    let pcm =
                        js_f32s(scope, &pcm, Scale::Pcm).map_err(|e| type_error(scope, &format!("onFrame: {e}")))?;
                    let timings =
                        js_to_json(scope, &timings).map_err(|e| type_error(scope, &format!("onFrame: {e}")))?;
                    Chunk::Frame { pcm, timings }
                } else {
                    let token = scope.arg(0);
                    let token = js_to_json(scope, &token).map_err(|e| type_error(scope, &format!("onToken: {e}")))?;
                    Chunk::Token { token }
                };
                count.set(count.get() + 1);
                if reply.send(Event::Chunk(chunk)).is_err() {
                    stopped.set(true);
                    return Ok(Value::Bool(false));
                }
                Ok(Value::Bool(true))
            },
        )
        .map_err(|e| e.to_string())?;
    Ok(Value::Object(callback.into_object()))
}

/// `{label, scores}`: scores as an object by label, an array aligned with the labels, or an array of
/// `{label, score}`.
fn classification(json: serde_json::Value, labels: &[String]) -> Result<Classification, String> {
    let label = json.get("label").cloned().ok_or("no label")?;
    let mut scores = std::collections::BTreeMap::new();
    match json.get("scores") {
        None | Some(serde_json::Value::Null) => {}
        Some(serde_json::Value::Object(map)) => {
            for (name, score) in map {
                scores.insert(name.clone(), score.as_f64().ok_or("a score that is not a number")?);
            }
        }
        Some(serde_json::Value::Array(items)) => {
            for (index, item) in items.iter().enumerate() {
                let (name, score) = match item {
                    serde_json::Value::Number(n) => (
                        labels.get(index).cloned().ok_or("more scores than labels")?,
                        n.as_f64().unwrap_or(f64::NAN),
                    ),
                    other => (
                        other
                            .get("label")
                            .map(|l| l.as_str().map_or_else(|| l.to_string(), str::to_string))
                            .ok_or("a score with no label")?,
                        other
                            .get("score")
                            .and_then(serde_json::Value::as_f64)
                            .ok_or("a score that is not a number")?,
                    ),
                };
                scores.insert(name, score);
            }
        }
        Some(_) => return Err("scores that are neither an object nor an array".to_string()),
    }
    Ok(Classification { label, scores })
}

/// A transcript object, or a bare string as its text.
fn transcript(js: &mut impl Js, value: &Value) -> Result<Transcript, String> {
    let json = js_to_json(js, value)?;
    match json {
        serde_json::Value::String(text) => Ok(Transcript {
            text: Some(text),
            ..Transcript::default()
        }),
        serde_json::Value::Null => Ok(Transcript::default()),
        other => serde_json::from_value(other).map_err(|e| format!("not a transcript: {e}")),
    }
}
