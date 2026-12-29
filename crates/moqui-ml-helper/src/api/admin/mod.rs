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

//! The versioned management API. Only the operator can opt in, set the readable roots and
//! choose mirrors. The manager takes ownership by replacing both bootstrap credentials.
//! The engine still makes no socket and can write no model file.

mod control;
mod transfer;
pub use transfer::worker;

use std::fs::{self, File};
use std::io::Write;
use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex};

use hyper::{header, Method, Request, Response};
use serde::{Deserialize, Serialize};
use serde_json::{json, Value as Json};

use super::{
    cli::Args,
    lock, routes,
    server::{Body, Cut, Out},
    Config, Keys, State,
};
use crate::standalone::{Model, ScriptDir, Settings, Standalone};

const VERSION: u32 = 1;

/// The server saves the two new keys in its vault *before* pairing. If it did not see
/// the answer, it asks status with its new admin key, retrying pair only on a 401.
/// Never return either key, including in a validation error.
#[derive(Clone, Serialize, Deserialize)]
struct Owner {
    admin: Keys,
    inference: Keys,
}

#[derive(Serialize, Deserialize)]
struct Saved {
    owner: Owner,
    models: Vec<Model>,
}

pub(super) enum Principal {
    Bootstrap,
    Manager,
    Inference(usize),
}

pub struct Admin {
    directory: PathBuf,
    _lease: File,
    bootstrap: Keys,
    owner: Mutex<Option<Owner>>,
    standalone: Standalone,
    scripts: ScriptDir,
    models: Mutex<Vec<Model>>,
    // Serialize changes without blocking the HTTP thread, health checks, or inference on other models.
    changing: Mutex<()>,
    worker: Mutex<transfer::Worker>,
    progress: Mutex<Json>,
}

fn io(error: std::io::Error) -> String {
    format!("helper management state: {error}")
}

impl Admin {
    pub(super) fn new(args: &Args, mut settings: Settings, inference: &Keys) -> Result<(Self, Config), String> {
        let path = args.admin_key.as_deref().ok_or("missing --admin-key")?;
        let bootstrap = Keys::read(path)?;
        if bootstrap.hashes.len() != 1 || inference.hashes.contains(&bootstrap.hashes[0]) {
            return Err("--admin-key must contain one key, distinct from every inference key".into());
        }
        let directory = args.admin_state.clone().unwrap_or_else(|| path.with_extension("state"));
        #[cfg(unix)]
        let create = {
            use std::os::unix::fs::DirBuilderExt;
            let mut create = fs::DirBuilder::new();
            create.mode(0o700);
            create
        };
        #[cfg(not(unix))]
        let create = fs::DirBuilder::new();
        if let Err(error) = create.create(&directory) {
            if error.kind() != std::io::ErrorKind::AlreadyExists {
                return Err(io(error));
            }
        }
        if !fs::symlink_metadata(&directory).map_err(io)?.is_dir() {
            return Err("--admin-state must be a dedicated directory".into());
        }
        let directory = directory.canonicalize().map_err(io)?;
        #[cfg(unix)]
        {
            use std::os::unix::fs::PermissionsExt;
            if fs::metadata(&directory).map_err(io)?.permissions().mode() & 0o077 != 0 {
                return Err("--admin-state must be private (chmod 700)".into());
            }
        }
        fs::create_dir_all(&settings.engine.models_location).map_err(io)?;
        let store = settings.engine.models_location.canonicalize().map_err(io)?;
        let overlaps = |a: &Path, b: &Path| a.starts_with(b) || b.starts_with(a);
        if overlaps(&store, &directory) {
            return Err("--admin-state and --models must be separate directories".into());
        }
        for root in &mut settings.engine.model_roots {
            *root = root.canonicalize().map_err(io)?;
            if overlaps(root, &directory) || overlaps(root, &store) {
                return Err("model-roots must be separate from --admin-state and --models".into());
            }
        }
        let lease = File::options()
            .write(true)
            .create(true)
            .truncate(false)
            .open(directory.join("lock"))
            .map_err(io)?;
        lease.try_lock().map_err(|_| "this helper state is already in use")?;
        let mut owner = None;
        match fs::read(directory.join("managed.json")) {
            Ok(bytes) => {
                let saved: Saved =
                    serde_json::from_slice(&bytes).map_err(|_| "invalid managed.json, restore the helper state")?;
                settings.models = saved.models;
                owner = Some(saved.owner);
            }
            Err(error) if error.kind() == std::io::ErrorKind::NotFound => (),
            Err(error) => return Err(io(error)),
        }
        let mut standalone = Standalone::open(settings)?;
        // In managed mode an external path is always read-only, including after restart.
        // Re-check the operator's roots before including anything in the sandbox.
        let models = if owner.is_some() {
            standalone.settings.models.clone()
        } else {
            standalone.offered()
        };
        let scripts = standalone.script_dir()?;
        standalone.store = moqui_ml_meta::store::Store::new(&store, standalone.settings.engine.model_roots.clone());
        for model in &models {
            if let Some(location) = &model.files_location {
                if let Some(entry) = standalone.catalog.get(&model.id) {
                    let checked = control::location(&standalone, entry, location);
                    if let Err(reason) = &checked {
                        tracing::error!(model = %model.id, "{reason}");
                    }
                    standalone.store.set_files_in_place(entry, Some(checked));
                }
            }
        }
        let config = standalone.build_config(&scripts, models.clone(), true)?;
        let worker = transfer::Worker::start(args)?;
        Ok((
            Self {
                directory,
                _lease: lease,
                bootstrap,
                owner: Mutex::new(owner),
                standalone,
                scripts,
                models: Mutex::new(models),
                changing: Mutex::new(()),
                worker: Mutex::new(worker),
                progress: Mutex::new(Json::Null),
            },
            config,
        ))
    }

    pub(super) fn directory(&self) -> &Path {
        &self.directory
    }

    pub(super) fn authenticate(&self, key: &str, managing: bool) -> Option<Principal> {
        match (&*lock(&self.owner), managing) {
            (Some(owner), true) => owner.admin.find(key).map(|_| Principal::Manager),
            (Some(owner), false) => owner.inference.find(key).map(Principal::Inference),
            (None, true) => self.bootstrap.find(key).map(|_| Principal::Bootstrap),
            (None, false) => None,
        }
    }

    fn save(&self, owner: Owner, models: Vec<Model>) -> Result<(), String> {
        let bytes = serde_json::to_vec(&Saved { owner, models }).map_err(|_| "could not encode helper settings")?;
        let partial = self.directory.join("managed.tmp");
        if partial.try_exists().map_err(io)? {
            fs::remove_file(&partial).map_err(io)?;
        }
        let mut file = File::create_new(&partial).map_err(io)?;
        file.write_all(&bytes).and_then(|()| file.sync_all()).map_err(io)?;
        fs::rename(&partial, self.directory.join("managed.json")).map_err(io)?;
        #[cfg(unix)]
        if let Err(error) = File::open(&self.directory).and_then(|dir| dir.sync_all()) {
            tracing::error!("the helper state was saved but the directory was not synced: {error}");
        }
        Ok(())
    }

    fn pair(&self, state: &State, body: &Json) -> Result<Json, String> {
        if lock(&self.owner).is_some() {
            return Err("this helper already has an owner".into());
        }
        let new_key = |field: &str| {
            let key = body[field].as_str().ok_or("pair requires adminKey and inferenceKey")?;
            if key.len() > 512
                || !key.bytes().all(|byte| byte.is_ascii_graphic())
                || self.bootstrap.find(key).is_some()
                || state.keys.as_ref().is_some_and(|keys| keys.find(key).is_some())
            {
                return Err("pair needs two fresh bearer keys");
            }
            Keys::parse(key).map_err(|_| "invalid replacement key")
        };
        let owner = Owner {
            admin: new_key("adminKey")?,
            inference: new_key("inferenceKey")?,
        };
        if owner.admin.hashes == owner.inference.hashes {
            return Err("the keys must be distinct".into());
        }
        self.save(owner.clone(), lock(&self.models).clone())?;
        *lock(&self.owner) = Some(owner);
        Ok(json!({"paired":true,"version":VERSION}))
    }
}

fn failure(message: &str) -> Json {
    json!({"version": VERSION, "error":{"message":message}})
}

fn error(status: u16, message: &str) -> Response<Body> {
    routes::json(status, &failure(message))
}

pub(super) async fn handle(
    state: Arc<State>,
    request: Request<hyper::body::Incoming>,
    bootstrap: bool,
) -> Response<Body> {
    let Some(action) = request.uri().path().strip_prefix("/moqui/v1/") else {
        return error(404, "unsupported management version (expected /moqui/v1/)");
    };
    let read = match action {
        "status" | "models" | "log" => true,
        "fit" | "place" | "load" | "unload" | "configure" | "check" | "pull" | "remove" | "copy" | "pair" => false,
        _ => return error(404, "unknown management command"),
    };
    if request.method() != if read { Method::GET } else { Method::POST } {
        return error(405, if read { "use GET" } else { "use POST" });
    }
    // Test ownership before reading any body. A request admitted using the bootstrap
    // credential must never turn into an authorized change after another request pairs.
    if action != "pair" && action != "status" && bootstrap {
        return error(403, "pair the helper first");
    }
    let stream = matches!(action, "pull" | "copy" | "remove" | "check")
        && request
            .headers()
            .get(header::ACCEPT)
            .and_then(|value| value.to_str().ok())
            .is_some_and(|value| value.split(',').any(|v| v.trim() == "text/event-stream"));
    let action = action.to_owned();
    let body = if read {
        Json::Null
    } else {
        if !routes::is_json(
            request
                .headers()
                .get(header::CONTENT_TYPE)
                .and_then(|h| h.to_str().ok()),
        ) {
            return error(415, "the request body must be application/json");
        }
        match routes::read_body(&state, request, 64 * 1024).await {
            Ok(bytes) => match serde_json::from_slice(&bytes) {
                Ok(data @ Json::Object(_)) => data,
                _ => return error(400, "expected a JSON object"),
            },
            Err(why) => return routes::refusal(&why),
        }
    };
    let stream_state = Arc::clone(&state);
    let answer = tokio::task::spawn_blocking(move || {
        let Some(admin) = &state.admin else {
            return (404, failure("management is off"));
        };
        let result = match action.as_str() {
            "status" => Ok(admin.status(&state)),
            "models" => Ok(admin.catalog(&state)),
            "log" => Ok(json!({"lines":crate::log::tail()})),
            _ => {
                let Ok(_guard) = admin.changing.try_lock() else {
                    return (409, failure("another management change is running"));
                };
                if action == "pair" {
                    admin.pair(&state, &body)
                } else {
                    admin.apply(&state, &action, &body)
                }
            }
        };
        match result {
            Ok(answer) => (200, answer),
            Err(why) => (400, failure(&why)),
        }
    });
    if stream {
        return events(stream_state, answer);
    }
    let (status, body) = answer
        .await
        .unwrap_or_else(|_| (500, failure("management command failed")));
    routes::json(status, &body)
}

/// Progress can be coalesced or dropped for a slow viewer. Closing the viewer leaves the
/// authorized transfer running. The final event contains the same JSON as a non-streamed request.
fn events(state: Arc<State>, mut task: tokio::task::JoinHandle<(u16, Json)>) -> Response<Body> {
    let (tx, pieces) = tokio::sync::mpsc::channel(8);
    let cut = Arc::new(Cut::default());
    let done = Arc::clone(&cut);
    let stall = state.limits.write_stall;
    tokio::spawn(async move {
        let mut tick = tokio::time::interval(std::time::Duration::from_millis(500));
        let frame = |kind: &str, body: &Json| Out::Data(bytes::Bytes::from(format!("event: {kind}\ndata: {body}\n\n")));
        loop {
            tokio::select! {
                result=&mut task=>{
                    let (status,body)=result.unwrap_or_else(|_|(500, failure("management command failed")));
                    let final_event=frame(if status==200 {"done"}else{"error"},&body);
                    done.end();
                    let _=tokio::time::timeout(stall,async {
                        let _=tx.send(final_event).await;
                        let _=tx.send(Out::End).await;
                    }).await;
                    break;
                }
                _=tick.tick()=>{
                    if tx.is_closed(){break;}
                    if let Some(admin)=&state.admin {
                        let _=tx.try_send(frame("progress",&lock(&admin.progress)));
                    }
                }
            }
        }
    });
    let mut response = Response::new(Body::Stream {
        pieces,
        cut,
        stall,
        wake: None,
        ended: false,
    });
    response.headers_mut().insert(
        header::CONTENT_TYPE,
        header::HeaderValue::from_static("text/event-stream"),
    );
    response
        .headers_mut()
        .insert(header::CACHE_CONTROL, header::HeaderValue::from_static("no-store"));
    response
}
