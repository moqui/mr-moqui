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

//! The helper's serve mode (plans/Candle-Vulkan.md §6, RH2; docs/interfaces/Ml-Helper.md, Serve mode):
//! `moqui-ml-helper serve`, an HTTP server speaking OpenAI's API from the helper's own engine, so a machine with a GPU
//! serves a server or a desktop on another. The API is moqui-ml-api's, which the server's gateway speaks too.
//!
//! - [`cli`]: the command line: the settings, the keys and the certificate read, the listener bound, all before the
//!   sandbox holds.
//! - [`config`]: the settings file: the `configure` the server would send and the models offered.
//! - [`keys`] and [`tls`]: the bearer keys (required unless the listener is on loopback) and HTTPS.
//! - `server`: the listener and its connections, each with its time limits, within a cap on connections.
//! - `routes`: the routes, the key, the body read within its limit and the request read by moqui-ml-api.
//! - `calls`: each call on a thread of its own through the engine's sessions (its queue, permits and batching), its
//!   answer whole or streamed; a client that goes away stops it.
//! - `form`: a transcription's multipart form.

use std::future::Future;
use std::net::TcpListener;
use std::sync::{Arc, Mutex, MutexGuard, PoisonError};
use std::time::Duration;

use moqui_ml::session::{Engine, EngineHooks, ModelSpec};
use moqui_ml_proto::message::DeviceInfo;

mod calls;
pub mod cli;
pub mod config;
mod form;
pub mod keys;
mod routes;
mod server;
pub mod tls;

pub use config::Config;
pub use keys::Keys;

fn lock<T>(mutex: &Mutex<T>) -> MutexGuard<'_, T> {
    mutex.lock().unwrap_or_else(PoisonError::into_inner)
}

/// The serve mode's bounds on its clients.
#[derive(Clone, Debug)]
pub struct Limits {
    /// The most bytes of a JSON body.
    pub json_body: usize,
    /// The most bytes of a transcription's audio (the server's `max-audio-bytes` default); its form may be
    /// [`FORM_OVERHEAD`] more.
    pub audio_bytes: u64,
    /// The connections open at once; one more is answered 503 (or, with TLS, closed).
    pub connections: usize,
    /// The time a request's head may take to come.
    pub header_timeout: Duration,
    /// The time a request's body may take to come.
    pub body_timeout: Duration,
    /// A TLS handshake's time.
    pub handshake_timeout: Duration,
    /// A connection with no request in hand and no traffic is closed after this.
    pub idle_timeout: Duration,
    /// A client that takes none of an answer for this long is gone: its connection is closed, which stops its call.
    pub write_stall: Duration,
}

/// The bytes of a transcription form past its audio: its text fields and the parts' headers.
pub const FORM_OVERHEAD: usize = 64 * 1024;

impl Default for Limits {
    fn default() -> Self {
        Limits {
            json_body: 8 * 1024 * 1024,
            audio_bytes: 10 * 1024 * 1024,
            connections: 64,
            header_timeout: Duration::from_secs(30),
            body_timeout: Duration::from_secs(120),
            handshake_timeout: Duration::from_secs(10),
            idle_timeout: Duration::from_secs(120),
            write_stall: Duration::from_secs(60),
        }
    }
}

/// What a serve-mode helper runs with, all read and its listener bound before its sandbox holds.
pub struct Setup {
    pub config: Config,
    /// The bearer keys; `None` serves without one (the command line allows it only on loopback).
    pub keys: Option<Keys>,
    /// HTTPS; `None` is plain HTTP (behind a reverse proxy that terminates TLS, or on loopback).
    pub tls: Option<Arc<rustls::ServerConfig>>,
    pub listener: TcpListener,
    /// Holds itself with Landlock to the configure's directories, the models and its port, and makes no new socket
    /// (seccomp): the binary does; a test, which serves in its own process, does not.
    pub confine: bool,
    pub limits: Limits,
    /// The devices its log says: detected (each GPU of this build opened and probed) when `None`.
    pub devices: Option<Vec<DeviceInfo>>,
}

/// A model offered: the engine's spec, and what its script's `info` said (a chat model's tool format and context).
struct Offered {
    spec: ModelSpec,
    info: Mutex<Option<ChatInfo>>,
}

/// A chat script's `info`.
#[derive(Clone, Debug, Default)]
struct ChatInfo {
    tool_format: Option<String>,
    context: Option<u64>,
}

/// What every connection and call shares.
struct State {
    engine: Engine,
    models: Vec<Offered>,
    keys: Option<Keys>,
    limits: Limits,
}

impl State {
    fn model(&self, id: &str) -> Option<usize> {
        self.models.iter().position(|model| model.spec.id == id)
    }
}

/// Serves `setup` until `shutdown` completes (the binary's never does: a signal ends it); the exit code.
pub fn run(setup: Setup, shutdown: impl Future<Output = ()> + Send + 'static) -> i32 {
    let Setup {
        config,
        keys,
        tls,
        listener,
        confine,
        limits,
        devices,
    } = setup;
    // the devices opened and probed before the sandbox holds, as the stdin mode's hello does: a GPU driver's files and
    // state are opened now
    let hello = crate::hello::hello(crate::VERSION, devices);
    for device in &hello.devices {
        tracing::info!(device = %device.name, free = ?device.free_bytes, total = ?device.total_bytes, "a device the engine computes on");
    }
    if confine {
        let port = listener.local_addr().map_or(0, |addr| addr.port());
        match crate::sandbox::confine_serving(&config.configure, &config.model_paths(), port) {
            Ok((true, how)) => tracing::info!("held by Landlock to its directories, its models and port {port}: {how}"),
            Ok((false, how)) => tracing::warn!("not held by Landlock: {how}"),
            Err(error) => tracing::warn!("not held by Landlock: {error}"),
        }
        match crate::sandbox::no_new_sockets() {
            Ok(()) => tracing::info!("no new socket (seccomp): it accepts on its listener only"),
            Err(error) => tracing::warn!("new sockets are not refused (seccomp): {error}"),
        }
    }
    let engine = Engine::new(config.configure.engine.clone().into(), EngineHooks::default());
    let models: Vec<Offered> = config
        .models
        .into_iter()
        .map(|spec| Offered {
            spec: spec.into(),
            info: Mutex::new(None),
        })
        .collect();
    tracing::info!(
        models = ?models.iter().map(|model| model.spec.id.as_str()).collect::<Vec<_>>(),
        keys = keys.is_some(),
        tls = tls.is_some(),
        "serving OpenAI's API"
    );
    let state = Arc::new(State {
        engine,
        models,
        keys,
        limits,
    });
    let runtime = match tokio::runtime::Builder::new_current_thread().enable_all().build() {
        Ok(runtime) => runtime,
        Err(error) => {
            tracing::error!("the server's runtime did not start: {error}");
            return 1;
        }
    };
    let code = runtime.block_on(server::serve(listener, Arc::clone(&state), tls, shutdown));
    drop(runtime);
    state.engine.shutdown();
    code
}

#[cfg(test)]
mod tests;
