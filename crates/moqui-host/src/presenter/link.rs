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

//! The node's links to its browser workers (plans/archive/Assist-Presenter.md §2.2, D23): each worker of
//! `calls/presenter@worker-urls` dialed over `ws://` with the bearer token of `@token` or `@token-file`, or, when none
//! is named, a child worker this node starts, which opens a loopback port and tells it on its standard output, with a
//! token of its own for each start: only the child's port is dialed, and only while it runs. A link that drops is dialed
//! again; while it is up the node keeps the worker's `BrowserWorker` row and pings it every
//! [`protocol::ROOM_SECONDS`]. A session on a worker whose link dropped ends (`workerGone`).

use std::collections::HashMap;
use std::io::BufRead as _;
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::{Arc, Mutex};
use std::time::Duration;

use futures_util::{SinkExt as _, StreamExt as _};
use moqui_core::context::ExecutionContextFactory;
use moqui_lib::error::Error;
use moqui_lib::object::Value;
use moqui_lib::sync::lock;
use serde_json::{json, Value as Json};
use tokio::sync::{mpsc, oneshot};
use tokio_tungstenite::tungstenite::Message;

use super::{services, Presenter, WORKER};
use crate::browser_worker::protocol;

/// Seconds between dials of a worker that could not be reached.
const REDIAL: Duration = Duration::from_secs(5);
/// The environment variable that hands a child worker its token.
const CHILD_TOKEN_ENV: &str = "MOQUI_PRESENTER_WORKER_TOKEN";
/// What the child worker gets of this server's environment beside what its Chromium does: how it writes its log.
const CHILD_LOG_ENV: &[&str] = &["moqui_conf__logging__*", "NO_COLOR"];

/// One worker's link.
pub(crate) struct WorkerLink {
    pub(crate) worker_id: String,
    pub(crate) label: String,
    /// On this machine: what goes over its `ws://` link stays here.
    near: bool,
    outgoing: mpsc::UnboundedSender<String>,
    pending: Mutex<HashMap<u64, oneshot::Sender<Json>>>,
    next_id: AtomicU64,
    /// `(sessions, maxSessions, sandbox)` as the worker last said.
    pub(crate) room: Mutex<(u64, u64, String)>,
}

impl WorkerLink {
    /// Send `message`, which has no reply.
    pub(crate) fn tell(&self, message: &Json) {
        let _ = self.outgoing.send(message.to_string());
    }

    /// Send `message` with a new `id` and wait up to `wait` for its reply.
    pub(crate) async fn request(&self, mut message: Json, wait: Duration) -> Result<Json, String> {
        let id = self.next_id.fetch_add(1, Ordering::Relaxed);
        message["id"] = json!(id);
        let (tx, rx) = oneshot::channel();
        lock(&self.pending).insert(id, tx);
        if self.outgoing.send(message.to_string()).is_err() {
            lock(&self.pending).remove(&id);
            return Err(format!("the link to browser worker {} is closed", self.label));
        }
        match tokio::time::timeout(wait, rx).await {
            Ok(Ok(reply)) => Ok(reply),
            Ok(Err(_)) => Err(format!("browser worker {} closed before answering", self.label)),
            Err(_) => {
                lock(&self.pending).remove(&id);
                Err(format!(
                    "browser worker {} did not answer in {} seconds",
                    self.label,
                    wait.as_secs()
                ))
            }
        }
    }

    /// Whether it may take a session now: its sandbox works and it has room.
    pub(crate) fn free(&self) -> Option<u64> {
        let (sessions, max, sandbox) = &*lock(&self.room);
        (sandbox == "ok" && sessions < max).then(|| max - sessions)
    }
}

/// The links of this node, by worker id.
#[derive(Default)]
pub(crate) struct Links {
    live: Mutex<HashMap<String, Arc<WorkerLink>>>,
}

impl Links {
    pub(crate) fn get(&self, worker_id: &str) -> Option<Arc<WorkerLink>> {
        lock(&self.live).get(worker_id).cloned()
    }

    /// Whether a worker is connected, with room or not.
    pub(crate) fn any(&self) -> bool {
        !lock(&self.live).is_empty()
    }

    /// The worker with the most room, if any has room (D17's rule within this node; AP2 adds the call's media node).
    pub(crate) fn roomiest(&self) -> Option<Arc<WorkerLink>> {
        lock(&self.live)
            .values()
            .filter_map(|link| link.free().map(|free| (free, Arc::clone(link))))
            .max_by_key(|(free, _)| *free)
            .map(|(_, link)| link)
    }

    /// A worker on this machine whose browser runs, with room for a session or not: for a picture of a page as its user,
    /// whose sign-in key and picture no link in the clear carries elsewhere.
    pub(crate) fn near(&self) -> Option<Arc<WorkerLink>> {
        let live = lock(&self.live);
        live.values()
            .find(|link| link.near && lock(&link.room).2 == "ok")
            .cloned()
    }

    /// Why no worker may take a session: none connected, or the first one's sandbox refusal.
    pub(crate) fn why_none(&self) -> String {
        let live = lock(&self.live);
        live.values()
            .map(|link| lock(&link.room).2.clone())
            .find(|sandbox| sandbox != "ok")
            .unwrap_or_else(|| {
                if live.is_empty() {
                    "no browser worker is connected".to_string()
                } else {
                    "every browser worker is full".to_string()
                }
            })
    }
}

/// Dial each worker of `calls/presenter@worker-urls`, or start a child worker when none is named.
pub(crate) fn start(factory: &Arc<ExecutionContextFactory>, presenter: &Arc<Presenter>) {
    let urls: Vec<String> = super::setting("worker-urls")
        .split(',')
        .map(str::trim)
        .filter(|url| !url.is_empty())
        .map(str::to_string)
        .collect();
    if urls.is_empty() {
        start_child(factory, presenter);
        return;
    }
    let token = match token() {
        Ok(token) => token,
        Err(err) => {
            tracing::error!("Assist presenter: the browser workers are not dialed: {err}");
            return;
        }
    };
    for url in urls {
        if !url.starts_with("ws://") {
            tracing::error!("Assist presenter: {url} in calls/presenter@worker-urls is not a ws:// URL; not dialed");
            continue;
        }
        let label = url.trim_start_matches("ws://").trim_end_matches('/').to_string();
        crate::edge::handle().spawn(dial_loop(Arc::downgrade(presenter), url, token.clone(), label));
    }
}

/// The token of `calls/presenter@token`, else of the file `@token-file` names (`~/` is the home directory).
fn token() -> Result<String, String> {
    if let Some(secret) = moqui_core::context::conf_env::secret("calls/presenter@token") {
        if !secret.is_empty() {
            return Ok(secret.to_string());
        }
    }
    let file = super::setting("token-file");
    if file.is_empty() {
        return Err("neither calls/presenter@token nor @token-file is set".to_string());
    }
    let path = match file.strip_prefix("~/") {
        Some(rest) => std::env::var_os("HOME")
            .map(std::path::PathBuf::from)
            .unwrap_or_default()
            .join(rest),
        None => std::path::PathBuf::from(&file),
    };
    std::fs::read_to_string(&path)
        .map(|text| text.trim().to_string())
        .ok()
        .filter(|text| !text.is_empty())
        .ok_or_else(|| format!("the token file {} could not be read", path.display()))
}

/// Start `moqui browser-worker` as a child on a loopback port it opens itself, with a token of its own, and dial it;
/// start it again when it exits. For development: a child runs as this node's user (§2.2).
fn start_child(factory: &Arc<ExecutionContextFactory>, presenter: &Arc<Presenter>) {
    if moqui_core::context::conf_env::setting("instance@instance-purpose").trim() == "production" {
        tracing::warn!(
            "Assist presenter: the browser worker runs as a child of this node, as its user, with its files in reach; \
             in production run it under a user of its own or in a container (plans/archive/Assist-Presenter.md §2.2)"
        );
    }
    let max_sessions = super::setting_number("max-sessions", 2);
    let temp = factory.runtime_dir().join("tmp");
    let presenter = Arc::downgrade(presenter);
    let spawned = std::thread::Builder::new()
        .name("moqui-presenter-child".to_string())
        .spawn(move || loop {
            let token = match moqui_core::user::random_string(40) {
                Ok(token) => token,
                Err(err) => {
                    tracing::error!("Assist presenter: no token for the child worker: {err}");
                    std::thread::sleep(REDIAL);
                    continue;
                }
            };
            let child =
                std::env::current_exe().and_then(|exe| child_command(&exe, &token, max_sessions, &temp).spawn());
            let mut child = match child {
                Ok(child) => child,
                Err(err) => {
                    tracing::error!("Assist presenter: the child browser worker did not start: {err}");
                    std::thread::sleep(REDIAL);
                    continue;
                }
            };
            // held open, and taken from the child, whose wait would close it: the child ends when this process does,
            // however that is
            let held = child.stdin.take();
            // what it says first is the port it holds, which no other process has while the child runs
            let mut said = child.stdout.take().map(std::io::BufReader::new);
            let task = said.as_mut().and_then(told_port).map(|port| {
                crate::edge::handle().spawn(dial_loop(
                    presenter.clone(),
                    format!("ws://127.0.0.1:{port}"),
                    token,
                    format!("child 127.0.0.1:{port}"),
                ))
            });
            if task.is_none() {
                tracing::error!("Assist presenter: the child browser worker told no port; it is not dialed");
                drop(held);
                let _ = child.kill();
                let _ = child.wait();
                std::thread::sleep(REDIAL);
                continue;
            }
            let status = child.wait();
            drop((held, said));
            if let Some(task) = task {
                task.abort();
            }
            if presenter.upgrade().is_none() {
                return;
            }
            tracing::warn!("Assist presenter: the child browser worker exited ({status:?}); starting it again");
            std::thread::sleep(REDIAL);
        });
    if let Err(err) = spawned {
        tracing::error!("Assist presenter: could not start the child worker's thread: {err}");
    }
}

/// Whether the worker at `url` is reached over loopback.
fn on_this_machine(url: &str) -> bool {
    url::Url::parse(url).is_ok_and(|url| match url.host() {
        Some(url::Host::Domain(name)) => name.eq_ignore_ascii_case("localhost"),
        Some(url::Host::Ipv4(address)) => address.is_loopback(),
        Some(url::Host::Ipv6(address)) => address.is_loopback(),
        None => false,
    })
}

/// The child worker's command: a loopback port of its own choice, the token and nothing else of this server's secrets in
/// its environment, and its standard input and output held by this node.
fn child_command(
    exe: &std::path::Path,
    token: &str,
    max_sessions: u64,
    temp: &std::path::Path,
) -> std::process::Command {
    let mut command = std::process::Command::new(exe);
    let passed: Vec<&str> = crate::chromium::process::CHROMIUM_ENV
        .iter()
        .chain(CHILD_LOG_ENV)
        .copied()
        .collect();
    moqui_lib::env::limit_child_env(&mut command, &passed);
    command
        .arg("browser-worker")
        .args(["--listen", "127.0.0.1:0"])
        .args(["--token-env", CHILD_TOKEN_ENV])
        .args(["--max-sessions", &max_sessions.to_string()])
        .arg("--temp")
        .arg(temp)
        .arg("--with-parent")
        .env(CHILD_TOKEN_ENV, token)
        .stdin(std::process::Stdio::piped())
        .stdout(std::process::Stdio::piped());
    command
}

/// The port in the child worker's first line ([`protocol::PORT_LINE`]); None when it ended, or said something else.
fn told_port(said: &mut impl std::io::BufRead) -> Option<u16> {
    let mut line = String::new();
    std::io::Read::take(&mut *said, 200).read_line(&mut line).ok()?;
    line.trim_end().strip_prefix(protocol::PORT_LINE)?.parse().ok()
}

/// Dial the worker at `url` until this node's presenter is gone, keeping one link up at a time.
async fn dial_loop(presenter: std::sync::Weak<Presenter>, url: String, token: String, label: String) {
    loop {
        let Some(live) = presenter.upgrade() else {
            return;
        };
        if let Err(err) = run_link(&live, &url, &token, &label).await {
            tracing::debug!("Assist presenter: the link to browser worker {label}: {err}");
        }
        drop(live);
        tokio::time::sleep(REDIAL).await;
    }
}

/// One link: connect, wait for `hello`, then read replies and events until it closes.
async fn run_link(presenter: &Arc<Presenter>, url: &str, token: &str, label: &str) -> Result<(), Error> {
    let request = tokio_tungstenite::tungstenite::ClientRequestBuilder::new(
        url.parse()
            .map_err(|err| Error::new(format!("{url} is not a URL: {err}")))?,
    )
    .with_header("Authorization", format!("Bearer {token}"));
    let (socket, _) = tokio_tungstenite::connect_async(request)
        .await
        .map_err(|err| Error::new(format!("could not connect: {err}")))?;
    let (mut sink, mut stream) = socket.split();
    let hello = match tokio::time::timeout(Duration::from_secs(10), stream.next()).await {
        Ok(Some(Ok(Message::Text(text)))) => serde_json::from_str::<Json>(&text).unwrap_or(Json::Null),
        _ => return Err(Error::new("no hello")),
    };
    if protocol::type_of(&hello) != "hello" {
        return Err(Error::new("the first message was not hello"));
    }
    let text = |name: &str| hello.get(name).and_then(Json::as_str).unwrap_or_default().to_string();
    let number = |name: &str| hello.get(name).and_then(Json::as_u64).unwrap_or(0);
    let worker_id = text("workerId");
    if worker_id.is_empty() {
        return Err(Error::new("the hello names no worker"));
    }
    let (outgoing, mut queue) = mpsc::unbounded_channel::<String>();
    let link = Arc::new(WorkerLink {
        worker_id: worker_id.clone(),
        label: label.to_string(),
        near: on_this_machine(url),
        outgoing,
        pending: Mutex::new(HashMap::new()),
        next_id: AtomicU64::new(1),
        room: Mutex::new((number("sessions"), number("maxSessions"), text("sandbox"))),
    });
    if lock(&link.room).2 != "ok" {
        tracing::warn!(
            "Assist presenter: browser worker {label} refuses sessions: {}",
            lock(&link.room).2
        );
    } else {
        tracing::info!("Assist presenter: connected to browser worker {label} ({worker_id})");
    }
    lock(&presenter.links.live).insert(worker_id.clone(), Arc::clone(&link));
    keep_row(presenter, &link, &text("version"), true);
    let writer = tokio::spawn(async move {
        let mut ping = tokio::time::interval(Duration::from_secs(protocol::ROOM_SECONDS));
        loop {
            tokio::select! {
                next = queue.recv() => match next {
                    Some(text) => if sink.send(Message::text(text)).await.is_err() { break },
                    None => break,
                },
                _ = ping.tick() => if sink.send(Message::text(json!({"type": "ping"}).to_string())).await.is_err() {
                    break
                },
            }
        }
    });
    while let Some(message) = stream.next().await {
        let text = match message {
            Ok(Message::Text(text)) => text.to_string(),
            Ok(Message::Close(_)) | Err(_) => break,
            Ok(_) => continue,
        };
        let Ok(message) = serde_json::from_str::<Json>(&text) else {
            continue;
        };
        match protocol::type_of(&message) {
            "reply" => {
                let waiter = message
                    .get("id")
                    .and_then(Json::as_u64)
                    .and_then(|id| lock(&link.pending).remove(&id));
                if let Some(waiter) = waiter {
                    let _ = waiter.send(message);
                }
            }
            "room" => {
                {
                    let mut room = lock(&link.room);
                    room.0 = message.get("sessions").and_then(Json::as_u64).unwrap_or(room.0);
                    room.1 = message.get("maxSessions").and_then(Json::as_u64).unwrap_or(room.1);
                }
                keep_row(presenter, &link, "", false);
            }
            "event" | "ended" => {
                if let Some(factory) = presenter.factory() {
                    let message = message.clone();
                    let worker = worker_id.clone();
                    tokio::task::spawn_blocking(move || services::worker_event(&factory, &worker, &message));
                }
            }
            _ => {}
        }
    }
    writer.abort();
    lock(&presenter.links.live).remove(&worker_id);
    lock(&link.pending).clear();
    if let Some(factory) = presenter.factory() {
        let worker = worker_id.clone();
        let _ = tokio::task::spawn_blocking(move || {
            services::worker_gone(&factory, &worker);
            drop_row(&factory, &worker);
        })
        .await;
    }
    Err(Error::new("closed"))
}

/// Write the worker's `BrowserWorker` row (failure tolerant: logged).
fn keep_row(presenter: &Arc<Presenter>, link: &Arc<WorkerLink>, version: &str, first: bool) {
    let Some(factory) = presenter.factory() else {
        return;
    };
    let link = Arc::clone(link);
    let version = version.to_string();
    tokio::task::spawn_blocking(move || {
        let (sessions, max, sandbox) = lock(&link.room).clone();
        let node = super::own_node(&factory);
        let written = services::in_context(&factory, |facade| {
            let now = moqui_core::user::stamp_value(moqui_core::user::now_millis());
            let mut row = facade.make_value(WORKER)?;
            row.set("workerId", Value::string(&link.worker_id));
            row.set("instanceId", Value::string(&node));
            row.set("label", Value::string(&link.label));
            row.set("maxSessions", Value::I64(i64::try_from(max).unwrap_or(i64::MAX)));
            row.set("sessions", Value::I64(i64::try_from(sessions).unwrap_or(i64::MAX)));
            row.set("sandbox", Value::string(&sandbox));
            if first {
                row.set("version", Value::string(&version));
                row.set("startedDate", now.clone());
            }
            row.set("heartbeatDate", now);
            facade.create_or_update_value(&row)
        });
        if let Err(err) = written {
            tracing::error!(
                "Assist presenter: the row of browser worker {} was not written: {err}",
                link.label
            );
        }
    });
}

fn drop_row(factory: &Arc<ExecutionContextFactory>, worker_id: &str) {
    let dropped = services::in_context(factory, |facade| {
        let mut row = facade.make_value(WORKER)?;
        row.set("workerId", Value::string(worker_id));
        facade.delete_value(&row)
    });
    if let Err(err) = dropped {
        tracing::error!("Assist presenter: the row of browser worker {worker_id} was not removed: {err}");
    }
}

#[cfg(test)]
#[path = "link_tests.rs"]
mod tests;
