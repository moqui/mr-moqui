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

//! The helper's serve mode (plans/archive/Candle-Vulkan.md §6, RH2; docs/interfaces/Ml-Helper.md, Serve mode):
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

pub mod admin;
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
    /// A chat's, where a model served sees images: they are in it as base64.
    pub image_body: usize,
    /// The most bytes of a transcription's audio (the server's `max-audio-bytes` default); its form may be
    /// [`FORM_OVERHEAD`] more.
    pub audio_bytes: u64,
    /// The connections open at once. One more evicts a pending connection (no request on it past the key yet) of the
    /// address group with the most pending, or when none may go is answered 503 (closed, with TLS).
    pub connections: usize,
    /// How long a pending connection is kept from eviction while its group holds no more pending than its cap (see
    /// `server::Slots`), so it has the time to send its request (a TLS handshake, a slow link).
    pub pending_grace: Duration,
    /// The time a new connection has to send a request that passes the key (its TLS handshake included).
    pub first_head_timeout: Duration,
    /// The time a request's head may take to come, and a keep-alive connection may wait for its next one (hyper's).
    pub header_timeout: Duration,
    /// The time a request's body may take to come.
    pub body_timeout: Duration,
    /// A TLS handshake's time.
    pub handshake_timeout: Duration,
    /// A client that takes none of an answer for this long is gone: its connection is closed, which stops its call. A
    /// streamed answer's client has this from the end of its call to take the rest.
    pub write_stall: Duration,
    /// How long past an engine call's `call_timeout` (from when the call is sent) it waits to hand its answer's pieces
    /// to a client reading slowly before it is stopped.
    pub answer_grace: Duration,
    /// How long a streamed chat says nothing before a comment tells its client that the model is at work.
    pub keep_alive: Duration,
}

/// The bytes of a transcription form past its audio: its text fields and the parts' headers.
pub const FORM_OVERHEAD: usize = 64 * 1024;

/// The exit code of a helper that would serve off loopback unconfined (2 is the arguments').
pub const EXIT_UNCONFINED: i32 = 3;

impl Default for Limits {
    fn default() -> Self {
        Limits {
            json_body: 8 * 1024 * 1024,
            image_body: {
                // the most images a request may have, as base64, and 1 MiB for its text
                const BODY: usize = 32 * 1024 * 1024;
                const { assert!(moqui_ml_proto::image::MAX_REQUEST_BYTES.div_ceil(3) * 4 + (1 << 20) <= BODY) };
                BODY
            },
            audio_bytes: 10 * 1024 * 1024,
            connections: 64,
            pending_grace: Duration::from_secs(3),
            first_head_timeout: Duration::from_secs(10),
            header_timeout: Duration::from_secs(30),
            body_timeout: Duration::from_secs(120),
            handshake_timeout: Duration::from_secs(10),
            write_stall: Duration::from_secs(60),
            answer_grace: Duration::from_secs(5),
            keep_alive: Duration::from_secs(15),
        }
    }
}

/// What a serve-mode helper runs with, all read and its listener bound before its sandbox holds.
pub struct Setup {
    /// Managed serve mode. Absent unless explicitly enabled with --admin-key.
    pub admin: Option<admin::Admin>,
    pub config: Config,
    /// The bearer keys; `None` serves without one (the command line allows it only on loopback).
    pub keys: Option<Keys>,
    /// HTTPS; `None` is plain HTTP (behind a reverse proxy that terminates TLS, or on loopback).
    pub tls: Option<Arc<rustls::ServerConfig>>,
    pub listener: TcpListener,
    /// Holds itself with Landlock to the configure's directories and the models, and makes no new socket (seccomp):
    /// the binary does; a test, which serves in its own process, does not.
    pub confine: bool,
    /// Refuses to serve unless both hold (a listener off loopback, without `--allow-unconfined`).
    pub strict: bool,
    pub limits: Limits,
    /// The devices its log says: detected (each GPU of this build opened and probed) when `None`.
    pub devices: Option<Vec<DeviceInfo>>,
}

/// A model offered: the engine's spec, a chat model's options at each reasoning level, and what its script's `info`
/// said (a chat model's tool format and context).
struct Offered {
    spec: ModelSpec,
    reasoning: Option<serde_json::Map<String, serde_json::Value>>,
    info: Mutex<Option<ChatInfo>>,
    /// Whether it sees images: its vision tower is here and on.
    sees: bool,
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
    models: Mutex<Vec<Arc<Offered>>>,
    admin: Option<admin::Admin>,
    hello: moqui_ml_proto::message::Hello,
    keys: Option<Keys>,
    limits: Limits,
    slots: std::sync::Arc<server::Slots>,
}

impl State {
    fn model(&self, id: &str) -> Option<Arc<Offered>> {
        lock(&self.models).iter().find(|model| model.spec.id == id).cloned()
    }
}

/// Holds the process with `apply` (Landlock's answer, seccomp's), saying how; `Err` with [`EXIT_UNCONFINED`] when
/// `strict` and either does not hold, the problems said as errors (else as warnings).
fn confined(
    strict: bool,
    apply: impl FnOnce() -> (Result<(bool, &'static str), String>, Result<(), String>),
) -> Result<(), i32> {
    let (landlock, seccomp) = apply();
    let landlock = match landlock {
        Ok((true, how)) => {
            tracing::info!("held by Landlock to its directories and its models, binding and connecting no port: {how}");
            Ok(())
        }
        Ok((false, how)) => Err(format!("not held by Landlock: {how}")),
        Err(error) => Err(format!("not held by Landlock: {error}")),
    };
    let seccomp = match seccomp {
        Ok(()) => {
            tracing::info!("no new socket (seccomp): it accepts on its listener only");
            Ok(())
        }
        Err(error) => Err(format!("new sockets are not refused (seccomp): {error}")),
    };
    for problem in [&landlock, &seccomp].into_iter().filter_map(|held| held.as_ref().err()) {
        if strict {
            tracing::error!("{problem}: a helper off loopback serves only confined (--allow-unconfined serves anyway)");
        } else {
            tracing::warn!("{problem}");
        }
    }
    if strict && (landlock.is_err() || seccomp.is_err()) {
        return Err(EXIT_UNCONFINED);
    }
    Ok(())
}

/// Serves `setup` until `shutdown` completes (the binary's does on a stop signal); the exit code.
pub fn run(setup: Setup, shutdown: impl Future<Output = ()> + Send + 'static) -> i32 {
    let Setup {
        admin,
        mut config,
        keys,
        tls,
        listener,
        confine,
        strict,
        limits,
        devices,
    } = setup;
    // the devices opened and probed before the sandbox holds, as the stdin mode's hello does: a GPU driver's files and
    // state are opened now
    if let Some(kernels) = &config.configure.kernel_cache {
        crate::hello::keep_cuda_kernels(kernels);
    }
    let hello = crate::hello::hello(crate::VERSION, devices);
    for device in &hello.devices {
        tracing::info!(device = %device.name, free = ?device.free_bytes, total = ?device.total_bytes, "a device the engine computes on");
    }
    if let Some(admin) = &admin {
        config.configure.spill = Some(admin.directory().to_path_buf());
    }
    if confine {
        let held = confined(strict, || {
            (
                crate::sandbox::confine_serving(&config.configure, &config.model_paths()),
                crate::sandbox::no_new_sockets(),
            )
        });
        if let Err(code) = held {
            return code;
        }
    }
    if keys.is_none() {
        tracing::warn!(
            "serving without keys: any program on this machine can use the engine, a reverse proxy on it too (give \
             --keys behind one); web pages are held off by the Host and Origin checks"
        );
    }
    moqui_ml::device::set_build_revision(crate::REVISION);
    let engine = Engine::new(moqui_ml::wire::engine_config(&config.configure), EngineHooks::default());
    let mut reasoning = config.reasoning;
    let models: Vec<Arc<Offered>> = config
        .models
        .into_iter()
        .map(|spec| {
            Arc::new(Offered {
                reasoning: reasoning.remove(&spec.id),
                sees: spec.sees(),
                spec: spec.into(),
                info: Mutex::new(None),
            })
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
        hello,
        admin,
        models: Mutex::new(models),
        keys,
        slots: server::Slots::new(&limits),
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
    // the kernels built since the last write, for the next start
    moqui_ml::device::save_kernel_caches();
    code
}

#[cfg(test)]
mod tests;
