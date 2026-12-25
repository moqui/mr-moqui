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

//! `moqui browser-worker` (plans/archive/Assist-Presenter.md §2.2): the process that runs the presenter sessions'
//! Chromium, one per session ([`session`]), and answers its nodes over the worker socket ([`protocol`]). It loads no
//! conf and opens no database: a worker in production runs under a user of its own or in a container, with nothing of
//! the node's.
//!
//! A node dials it (`ws://`, `Authorization: Bearer <token>`, the token from `--token-file` or `--token-env`, compared
//! in constant time). The sessions a connection starts are that connection's: they end when it closes or has been
//! silent for [`protocol::SILENT_SECONDS`]. At start the worker launches Chromium once to see that it runs with its
//! sandbox (never `--no-sandbox`); when it does not, every `hello` says why and every `start` is refused (`sandbox`).

pub(crate) mod axtree;
pub(crate) mod overlay;
pub mod picture;
pub mod protocol;
pub(crate) mod proxy;
pub(crate) mod session;

use std::collections::HashMap;
use std::net::SocketAddr;
use std::path::PathBuf;
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

use futures_util::{SinkExt as _, StreamExt as _};
use moqui_lib::error::Error;
use moqui_lib::sync::lock;
use serde_json::{json, Value};
use tokio::net::{TcpListener, TcpStream};
use tokio::sync::mpsc;
use tokio_tungstenite::tungstenite::handshake::server::{ErrorResponse, Request, Response};
use tokio_tungstenite::tungstenite::Message;

use self::protocol::{refusal, type_of, ROOM_SECONDS, SILENT_SECONDS};
use self::session::{Session, StartSpec};

/// Sessions per worker when `--max-sessions` names none (§2.12).
const MAX_SESSIONS: usize = 2;
/// Largest message a node may send.
const MAX_MESSAGE: usize = 1024 * 1024;

/// The worker's settings, from its command line.
#[derive(Clone, Debug)]
pub struct WorkerOptions {
    pub listen: SocketAddr,
    pub token: String,
    pub max_sessions: usize,
    pub chromium: Option<PathBuf>,
    pub temp: PathBuf,
    /// End when standard input closes: a child's, held open by the server that started it, so it never outlives that.
    /// The port it listens on is its first line on standard output, so it may be any free one (`--listen` with port 0).
    pub with_parent: bool,
}

impl WorkerOptions {
    /// The options of `args` (after `browser-worker`).
    ///
    /// # Errors
    ///
    /// Why the command line is not one the worker runs with.
    pub fn parse(args: &[String]) -> Result<Self, String> {
        let mut listen = None;
        let mut token = None;
        let mut max_sessions = MAX_SESSIONS;
        let mut chromium = None;
        let mut temp = std::env::temp_dir();
        let mut with_parent = false;
        let mut rest = args.iter();
        while let Some(arg) = rest.next() {
            let mut value = || rest.next().cloned().ok_or_else(|| format!("{arg} needs a value"));
            match arg.as_str() {
                "--listen" => {
                    let text = value()?;
                    listen = Some(
                        text.parse::<SocketAddr>()
                            .map_err(|_| format!("--listen {text} is not an address and port"))?,
                    );
                }
                "--token-file" => {
                    let file = value()?;
                    let text = std::fs::read_to_string(&file).map_err(|err| format!("could not read {file}: {err}"))?;
                    token = Some(text.trim().to_string());
                }
                "--token-env" => {
                    let name = value()?;
                    token = Some(
                        std::env::var(&name)
                            .map_err(|_| format!("{name} is not set"))?
                            .trim()
                            .to_string(),
                    );
                }
                "--max-sessions" => {
                    let text = value()?;
                    max_sessions = text
                        .parse()
                        .ok()
                        .filter(|n| (1..=64).contains(n))
                        .ok_or_else(|| format!("--max-sessions {text} is not 1 to 64"))?;
                }
                "--chromium" => chromium = Some(PathBuf::from(value()?)),
                "--temp" => temp = PathBuf::from(value()?),
                "--with-parent" => with_parent = true,
                other => return Err(format!("unknown option {other}")),
            }
        }
        let listen = listen.ok_or("--listen ADDR is required")?;
        if listen.port() == 0 && !with_parent {
            return Err("--listen needs a port".to_string());
        }
        let token = token
            .filter(|token| !token.is_empty())
            .ok_or("--token-file or --token-env is required")?;
        Ok(Self {
            listen,
            token,
            max_sessions,
            chromium,
            temp,
            with_parent,
        })
    }
}

/// Run the worker with its command line (after `browser-worker`); the exit status.
pub fn main(args: &[String]) -> i32 {
    crate::logging::install();
    let options = match WorkerOptions::parse(args) {
        Ok(options) => options,
        Err(why) => {
            eprintln!("moqui browser-worker: {why}");
            eprintln!(
                "usage: moqui browser-worker --listen ADDR (--token-file FILE | --token-env NAME) [--max-sessions N] \
                 [--chromium PATH] [--temp DIR] [--with-parent]"
            );
            return 2;
        }
    };
    let runtime = match tokio::runtime::Builder::new_multi_thread().enable_all().build() {
        Ok(runtime) => runtime,
        Err(err) => {
            eprintln!("moqui browser-worker: could not start: {err}");
            return 1;
        }
    };
    match runtime.block_on(serve(options)) {
        Ok(()) => 0,
        Err(err) => {
            eprintln!("moqui browser-worker: {err}");
            1
        }
    }
}

/// The worker's state, shared by its connections.
pub struct Worker {
    pub id: String,
    options: WorkerOptions,
    binary: Result<PathBuf, String>,
    /// `ok`, or why sessions are refused.
    sandbox: String,
    sessions: Mutex<Slots>,
    /// The pictures taken at once, beside the sessions.
    pictures: tokio::sync::Semaphore,
    /// The pictures being taken, by name, to stop one.
    stops: Mutex<HashMap<String, Arc<tokio::sync::Notify>>>,
}

#[derive(Default)]
struct Slots {
    live: HashMap<String, Arc<Session>>,
    starting: usize,
}

impl Worker {
    /// The worker: its Chromium found and tried once.
    pub async fn new(options: WorkerOptions) -> Arc<Self> {
        let configured = options
            .chromium
            .as_ref()
            .map(|path| path.display().to_string())
            .unwrap_or_default();
        let binary = crate::chromium::find_worker_browser(&configured);
        // its profiles' directory, which a fresh runtime (a child's runtime/tmp) may not have yet
        if let Err(err) = std::fs::create_dir_all(&options.temp) {
            tracing::error!("browser worker: {} could not be made: {err}", options.temp.display());
        }
        let sandbox = match &binary {
            Ok(binary) => probe(binary, &options.temp).await,
            Err(why) => why.clone(),
        };
        if sandbox != "ok" {
            tracing::error!("browser worker: sessions are refused: {sandbox}");
        }
        let id = moqui_core::user::random_string(12).unwrap_or_else(|_| format!("worker-{}", std::process::id()));
        Arc::new(Self {
            id,
            options,
            binary,
            sandbox,
            sessions: Mutex::new(Slots::default()),
            pictures: tokio::sync::Semaphore::new(picture::AT_ONCE),
            stops: Mutex::new(HashMap::new()),
        })
    }

    fn counts(&self) -> (usize, usize) {
        let slots = lock(&self.sessions);
        (slots.live.len() + slots.starting, self.options.max_sessions)
    }

    fn hello(&self) -> Value {
        let (sessions, max) = self.counts();
        json!({
            "type": "hello", "workerId": self.id, "version": env!("CARGO_PKG_VERSION"),
            "maxSessions": max, "sessions": sessions, "sandbox": self.sandbox,
        })
    }

    fn room(&self) -> Value {
        let (sessions, max) = self.counts();
        json!({ "type": "room", "sessions": sessions, "maxSessions": max })
    }

    /// Start a session, keeping a slot for it meanwhile.
    async fn start(
        &self,
        message: &Value,
        events: mpsc::UnboundedSender<Value>,
    ) -> Result<Arc<Session>, (&'static str, String)> {
        if self.sandbox != "ok" {
            return Err(("sandbox", self.sandbox.clone()));
        }
        let binary = self.binary.clone().map_err(|why| ("sandbox", why))?;
        let spec = StartSpec::from_message(message).map_err(|why| ("badRequest", why))?;
        {
            let mut slots = lock(&self.sessions);
            if slots.live.contains_key(&spec.session) {
                return Err(("badRequest", format!("session {} is already here", spec.session)));
            }
            if slots.live.len() + slots.starting >= self.options.max_sessions {
                return Err(("busy", "this worker has no room".to_string()));
            }
            slots.starting += 1;
        }
        let id = spec.session.clone();
        let started = Session::start(&binary, &self.options.temp, spec, events).await;
        let mut slots = lock(&self.sessions);
        slots.starting = slots.starting.saturating_sub(1);
        match started {
            Ok(session) => {
                slots.live.insert(id, Arc::clone(&session));
                Ok(session)
            }
            Err(err) => Err(("failed", err.to_string())),
        }
    }

    /// A picture of a page as its user.
    async fn picture(&self, message: &Value) -> session::Answer {
        if self.sandbox != "ok" {
            return Err(("sandbox", self.sandbox.clone()));
        }
        let binary = self.binary.clone().map_err(|why| ("sandbox", why))?;
        let name = message["picture"].as_str().unwrap_or_default().to_string();
        let stop = Arc::new(tokio::sync::Notify::new());
        lock(&self.stops).insert(name.clone(), Arc::clone(&stop));
        let taken = async {
            let _permit = picture::turn(&self.pictures).await?;
            picture::take(&binary, &self.options.temp, message).await
        };
        // left half way, its browser is killed
        let answer = tokio::select! {
            answer = taken => answer,
            () = stop.notified() => Err(("stopped", "stopped".to_string())),
        };
        lock(&self.stops).remove(&name);
        answer
    }

    fn stop_picture(&self, name: &str) {
        if let Some(stop) = lock(&self.stops).get(name) {
            stop.notify_one();
        }
    }

    fn session(&self, id: &str) -> Option<Arc<Session>> {
        lock(&self.sessions).live.get(id).cloned()
    }

    /// End every session and picture, their browsers and profiles with them.
    async fn end_all(&self) {
        for stop in lock(&self.stops).values() {
            stop.notify_one();
        }
        let sessions: Vec<String> = lock(&self.sessions).live.keys().cloned().collect();
        for session in sessions {
            self.end(&session).await;
        }
        // the pictures' browsers are killed as their tasks end
        let until = Instant::now() + Duration::from_secs(5);
        while !lock(&self.stops).is_empty() && Instant::now() < until {
            tokio::time::sleep(Duration::from_millis(50)).await;
        }
    }

    /// End session `id`; false when it is not here.
    async fn end(&self, id: &str) -> bool {
        let session = lock(&self.sessions).live.remove(id);
        match session {
            Some(session) => {
                session.close().await;
                true
            }
            None => false,
        }
    }
}

/// Start Chromium once with the session's arguments and see it answer: `ok`, or why it does not run.
async fn probe(binary: &std::path::Path, temp: &std::path::Path) -> String {
    let profile = match moqui_lib::private_fs::new_dir_in(temp, "moqui-presenter-probe") {
        Ok(profile) => profile,
        Err(err) => return format!("could not make a profile in {}: {err}", temp.display()),
    };
    let args: Vec<String> = crate::chromium::launch_args()
        .iter()
        .map(|arg| (*arg).to_string())
        .collect();
    let owned = binary.to_path_buf();
    let spawned = tokio::task::spawn_blocking(move || {
        crate::chromium::process::ChromiumProcess::spawn(&owned, profile, &args, "presenter")
    })
    .await;
    let (process, endpoint) = match spawned {
        Ok(Ok(started)) => started,
        Ok(Err(err)) => return format!("Chromium did not start: {err}"),
        Err(err) => return format!("Chromium did not start: {err}"),
    };
    let answered = crate::chromium::process::connect(endpoint, binary, "presenter-probe").await;
    let _ = tokio::task::spawn_blocking(move || drop(process)).await;
    match answered {
        Ok(_) => "ok".to_string(),
        Err(err) => format!("Chromium did not run with its sandbox: {err}"),
    }
}

/// Listen and serve each node that dials.
///
/// # Errors
///
/// Returns an error when the address cannot be opened.
pub async fn serve(options: WorkerOptions) -> Result<(), Error> {
    let listener = TcpListener::bind(options.listen)
        .await
        .map_err(|err| Error::new(format!("could not listen on {}: {err}", options.listen)))?;
    if options.with_parent {
        let port = listener
            .local_addr()
            .map_err(|err| Error::new(format!("the port could not be read: {err}")))?
            .port();
        let mut out = std::io::stdout();
        std::io::Write::write_all(&mut out, format!("{}{port}\n", protocol::PORT_LINE).as_bytes())
            .and_then(|()| std::io::Write::flush(&mut out))
            .map_err(|err| Error::new(format!("the port could not be told: {err}")))?;
    }
    let worker = Worker::new(options).await;
    tracing::info!(address = %listener.local_addr().map(|a| a.to_string()).unwrap_or_default(), "browser worker listening");
    if worker.options.with_parent {
        let closed = parent_gone();
        tokio::select! {
            () = serve_on(listener, Arc::clone(&worker)) => {}
            () = closed => tracing::info!("browser worker: the server that started it is gone"),
        }
        worker.end_all().await;
        return Ok(());
    }
    serve_on(listener, worker).await;
    Ok(())
}

/// Ready once standard input closes. A thread of its own reads it, which the process does not wait for.
async fn parent_gone() {
    let (closed, gone) = tokio::sync::oneshot::channel();
    let reader = std::thread::Builder::new()
        .name("moqui-browser-parent".to_string())
        .spawn(move || {
            let mut buffer = [0_u8; 64];
            while std::io::Read::read(&mut std::io::stdin(), &mut buffer).is_ok_and(|read| read > 0) {}
            let _ = closed.send(());
        });
    match reader {
        Ok(_) => {
            let _ = gone.await;
        }
        Err(err) => {
            tracing::error!("browser worker: standard input is not watched: {err}");
            std::future::pending::<()>().await;
        }
    }
}

/// How long a connection may take to send its handshake, before which it holds no session.
const HANDSHAKE_WAIT: std::time::Duration = std::time::Duration::from_secs(5);
/// The most connections at once that have not finished their handshake; more are closed at once.
const MAX_HANDSHAKING: usize = 16;

/// Serve the nodes that dial `listener`.
pub async fn serve_on(listener: TcpListener, worker: Arc<Worker>) {
    let handshaking = Arc::new(tokio::sync::Semaphore::new(MAX_HANDSHAKING));
    loop {
        let Ok((stream, peer)) = listener.accept().await else {
            continue;
        };
        // a peer that opens connections and never finishes a handshake holds at most these, each for a moment
        let Ok(permit) = Arc::clone(&handshaking).try_acquire_owned() else {
            tracing::warn!(%peer, "browser worker: too many connections waiting for their handshake; closed");
            continue;
        };
        let worker = Arc::clone(&worker);
        tokio::spawn(async move {
            if let Err(why) = connection(stream, worker, permit).await {
                tracing::info!(%peer, "browser worker: connection ended: {why}");
            }
        });
    }
}

/// Whether `request` carries `Authorization: Bearer <token>`.
fn authorized(request: &Request, token: &str) -> bool {
    request
        .headers()
        .get("authorization")
        .and_then(|value| value.to_str().ok())
        .and_then(|value| value.strip_prefix("Bearer "))
        .is_some_and(|given| moqui_lib::codec::constant_time_eq(given.trim().as_bytes(), token.as_bytes()))
}

/// One node's connection.
async fn connection(
    stream: TcpStream,
    worker: Arc<Worker>,
    permit: tokio::sync::OwnedSemaphorePermit,
) -> Result<(), String> {
    let token = worker.options.token.clone();
    // tungstenite's handshake callback: its error is the response it sends
    #[allow(clippy::result_large_err)]
    let check = move |request: &Request, response: Response| -> Result<Response, ErrorResponse> {
        if authorized(request, &token) {
            Ok(response)
        } else {
            let mut refused = ErrorResponse::new(Some("not authorized".to_string()));
            *refused.status_mut() = tokio_tungstenite::tungstenite::http::StatusCode::UNAUTHORIZED;
            Err(refused)
        }
    };
    let config = tokio_tungstenite::tungstenite::protocol::WebSocketConfig::default()
        .max_message_size(Some(MAX_MESSAGE))
        .max_frame_size(Some(MAX_MESSAGE));
    let socket = tokio::time::timeout(
        HANDSHAKE_WAIT,
        tokio_tungstenite::accept_hdr_async_with_config(stream, check, Some(config)),
    )
    .await
    .map_err(|_| "no handshake in time".to_string())?
    .map_err(|err| format!("handshake: {err}"))?;
    drop(permit);
    let (mut sink, mut stream) = socket.split();
    let (out, mut queue) = mpsc::unbounded_channel::<Value>();
    let writer = tokio::spawn(async move {
        while let Some(message) = queue.recv().await {
            if sink.send(Message::text(message.to_string())).await.is_err() {
                break;
            }
        }
        let _ = sink.close().await;
    });
    // the sessions this connection started, and their events and ends, which it passes on
    let owned: Arc<Mutex<Vec<String>>> = Arc::default();
    let (events, mut event_queue) = mpsc::unbounded_channel::<Value>();
    let relay = {
        let out = out.clone();
        let owned = Arc::clone(&owned);
        let worker = Arc::clone(&worker);
        tokio::spawn(async move {
            while let Some(event) = event_queue.recv().await {
                let session = event.get("session").and_then(Value::as_str).unwrap_or("").to_string();
                if !lock(&owned).contains(&session) {
                    continue;
                }
                if type_of(&event) == "ended" {
                    lock(&owned).retain(|id| *id != session);
                    worker.end(&session).await;
                }
                let _ = out.send(event);
            }
        })
    };
    let _ = out.send(worker.hello());
    let mut room = tokio::time::interval(Duration::from_secs(ROOM_SECONDS));
    room.tick().await;
    let mut heard = Instant::now();
    let reason = loop {
        tokio::select! {
            _ = room.tick() => {
                if heard.elapsed() > Duration::from_secs(SILENT_SECONDS) {
                    break "silent";
                }
                let _ = out.send(worker.room());
            }
            message = stream.next() => {
                let text = match message {
                    Some(Ok(Message::Text(text))) => text.to_string(),
                    Some(Ok(Message::Ping(_) | Message::Pong(_) | Message::Binary(_) | Message::Frame(_))) => {
                        heard = Instant::now();
                        continue;
                    }
                    Some(Ok(Message::Close(_))) | None => break "closed",
                    Some(Err(_)) => break "broken",
                };
                heard = Instant::now();
                let Ok(message) = serde_json::from_str::<Value>(&text) else {
                    let _ = out.send(refusal(&Value::Null, "badRequest", "not JSON"));
                    continue;
                };
                let worker = Arc::clone(&worker);
                let out = out.clone();
                let events = events.clone();
                let owned = Arc::clone(&owned);
                tokio::spawn(async move { handle(&worker, message, &out, events, &owned).await });
            }
        }
    };
    // the node is gone: its sessions end with it
    let sessions: Vec<String> = lock(&owned).drain(..).collect();
    for session in sessions {
        worker.stop_picture(&session);
        worker.end(&session).await;
        tracing::info!(session, "browser worker: session ended, its node {reason}");
    }
    relay.abort();
    drop(out);
    let _ = writer.await;
    Ok(())
}

/// One message of a node.
async fn handle(
    worker: &Worker,
    message: Value,
    out: &mpsc::UnboundedSender<Value>,
    events: mpsc::UnboundedSender<Value>,
    owned: &Mutex<Vec<String>>,
) {
    let id = message.get("id").cloned().unwrap_or(Value::Null);
    let session_id = message.get("session").and_then(Value::as_str).unwrap_or("").to_string();
    let reply = match type_of(&message) {
        "ping" => return,
        "stop" => {
            worker.stop_picture(message["picture"].as_str().unwrap_or_default());
            return;
        }
        "start" => {
            lock(owned).push(session_id.clone());
            match worker.start(&message, events).await {
                // the node ended it, or its connection closed, while its browser started
                Ok(_) if !lock(owned).contains(&session_id) => {
                    worker.end(&session_id).await;
                    refusal(&id, "notFound", "the session was ended while it started")
                }
                Ok(session) => protocol::answer(&id, json!({ "captureTitle": session.capture_title })),
                Err((error, why)) => {
                    lock(owned).retain(|owned| *owned != session_id);
                    refusal(&id, error, &why)
                }
            }
        }
        "picture" => {
            let name = message["picture"].as_str().unwrap_or_default().to_string();
            lock(owned).push(name.clone());
            let taken = worker.picture(&message).await;
            lock(owned).retain(|owned| *owned != name);
            match taken {
                Ok(answer) => protocol::answer(&id, answer),
                Err((error, why)) => refusal(&id, error, &why),
            }
        }
        "command" if !lock(owned).contains(&session_id) => refusal(&id, "notFound", "no such session here"),
        "command" => match worker.session(&session_id) {
            None => refusal(&id, "notFound", "no such session here"),
            Some(session) => {
                let command = message.get("command").cloned().unwrap_or(Value::Null);
                match moqui_llm::browser::BrowserCommand::parse(&command) {
                    Err(why) => refusal(&id, "badRequest", &why),
                    Ok(command) => match session.command(&command).await {
                        Ok(answer) => protocol::answer(&id, answer),
                        Err((error, why)) => refusal(&id, error, &why),
                    },
                }
            }
        },
        // the call tab (AP2): `path` (the call page with its query), `key` (the chat user's one-time key), `signIn`
        // (its path), `audio`
        "call" if !lock(owned).contains(&session_id) => refusal(&id, "notFound", "no such session here"),
        "call" => match worker.session(&session_id) {
            None => refusal(&id, "notFound", "no such session here"),
            Some(session) => {
                let text = |name: &str| message.get(name).and_then(Value::as_str).unwrap_or("").to_string();
                let (path, key, sign_in) = (text("path"), text("key"), text("signIn"));
                if !path.starts_with('/') || key.is_empty() || !sign_in.starts_with('/') {
                    refusal(&id, "badRequest", "call needs path, key and signIn")
                } else {
                    let audio = message.get("audio").and_then(Value::as_bool).unwrap_or(false);
                    match session.open_call(&path, &key, &sign_in, audio).await {
                        Ok(answer) => protocol::answer(&id, answer),
                        Err((error, why)) => refusal(&id, error, &why),
                    }
                }
            }
        },
        "end" => {
            let mine = lock(owned).contains(&session_id);
            lock(owned).retain(|owned| *owned != session_id);
            if mine && worker.end(&session_id).await {
                protocol::answer(&id, json!({}))
            } else {
                refusal(&id, "notFound", "no such session here")
            }
        }
        other => refusal(&id, "badRequest", &format!("unknown message {other}")),
    };
    let _ = out.send(reply);
}

#[cfg(test)]
#[path = "tests.rs"]
mod tests;
