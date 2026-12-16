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

//! What every container run of the Dev AIDE shares: Run locally's in a job's image (`crate::local_run`) and an agent's
//! specs and commands ([`agent`]). The container engine on this machine, the tree a run works on ([`tree`]), the runs this
//! server follows, following one to its end within its limits, the line runs wait in, and the cleanup. A container is the
//! CI driver's (`moqui_git::ci::driver::docker::start_local`), kept in as a pool's job is.

use std::collections::{BTreeMap, VecDeque};
use std::path::{Path, PathBuf};
use std::sync::{Condvar, Mutex};
use std::time::{Duration, Instant};

use moqui_core::context::{Error, ExecutionContext};
use moqui_core::native::{NativeRegistry, Parameters, ServiceInfo};
use moqui_git::ci::driver::docker::{ContainerInfo, DockerHost, Engine};
use moqui_git::ci::driver::{server_id, server_name_part, LABEL_SERVER};
use moqui_lib::error::Error as LibError;
use moqui_lib::object::Value;
use moqui_lib::sync::lock;

use crate::tier::Tier;
use crate::workspace::{flag, json_value, Context};

// the agent's tools that run on these two take more of them than the Dev AIDE's own services do
#[allow(dead_code)]
pub(crate) mod agent;
mod folder;
#[allow(dead_code)]
pub(crate) mod tree;

pub(crate) fn register(registry: &mut NativeRegistry) -> Result<(), Error> {
    registry.service_function(moqui_core::service_location!(get_agent_container), get_agent_container)?;
    registry.service_function(
        moqui_core::service_location!(sweep_container_runs),
        sweep_container_runs,
    )
}

/// The labels of a run's container, with the CI driver's server label: the runtime whose server made it (two servers on one
/// machine may have one server id), the user, the run's name, and the Assist conversation of an agent's run.
pub const LABEL_RUNTIME: &str = "moqui.devaide.runtime";
pub const LABEL_USER: &str = "moqui.devaide.user";
pub const LABEL_RUN: &str = "moqui.devaide.run";
pub const LABEL_CONVERSATION: &str = "moqui.devaide.conversation";

/// How long an ended run in a job's image stays for its user to read its log, when they do not remove it.
const KEPT_ENDED: i64 = 24 * 3600;

/// What tells the containers of the server of `runtime` from another's on this machine.
fn runtime_key(runtime: &Path) -> String {
    let runtime = std::fs::canonicalize(runtime).unwrap_or_else(|_| runtime.to_path_buf());
    let mut key = crate::workspace::sha256(runtime.as_os_str().as_encoded_bytes());
    key.truncate(16);
    key
}

/// The labels every run's container has.
pub(crate) fn labels(runtime: &Path, name: &str, user: &str) -> Vec<(String, String)> {
    vec![
        (LABEL_SERVER.to_string(), server_id()),
        (LABEL_RUNTIME.to_string(), runtime_key(runtime)),
        (LABEL_USER.to_string(), user.to_string()),
        (LABEL_RUN.to_string(), name.to_string()),
    ]
}

/// The filters that find the containers this server made, of `user` alone when one is given.
pub(crate) fn own_filters(runtime: &Path, user: Option<&str>) -> Vec<String> {
    let mut filters = vec![
        format!("{LABEL_SERVER}={}", server_id()),
        format!("{LABEL_RUNTIME}={}", runtime_key(runtime)),
    ];
    filters.extend(user.map(|user| format!("{LABEL_USER}={user}")));
    filters
}

/// A new run's name, which its container has: `prefix`, this server's name part and a random tag.
pub(crate) fn run_name(prefix: &str) -> Result<String, LibError> {
    let tag = moqui_core::user::random_string(12)?.to_ascii_lowercase();
    Ok(format!("{prefix}{}-{tag}", server_name_part()))
}

// ---- the engine ----

/// A container engine on this machine.
pub(crate) struct LocalEngine {
    pub host: DockerHost,
    pub socket: PathBuf,
    pub engine: Engine,
}

impl LocalEngine {
    pub(crate) fn name(&self) -> &'static str {
        match self.engine {
            Engine::Docker => "docker",
            Engine::Podman => "podman",
        }
    }
}

/// The sockets of a container engine on this machine, in the order they are asked: `DOCKER_HOST`, a person's own choice,
/// when it names a Unix socket; a rootless Podman's (in `XDG_RUNTIME_DIR`, else `/run/user/<uid>` of the server's OS user
/// `uid`), whose containers' user is no user of the host; then Docker's and a rootful Podman's, whose daemon is root.
#[must_use]
pub fn engine_sockets(docker_host: Option<&str>, runtime_dir: Option<&str>, uid: Option<u32>) -> Vec<PathBuf> {
    let mut sockets = Vec::new();
    if let Some(socket) = docker_host.and_then(|host| host.trim().strip_prefix("unix://")) {
        sockets.push(PathBuf::from(socket));
    }
    if let Some(dir) = runtime_dir.map(str::trim).filter(|dir| dir.starts_with('/')) {
        sockets.push(Path::new(dir).join("podman/podman.sock"));
    }
    if let Some(uid) = uid {
        sockets.push(PathBuf::from(format!("/run/user/{uid}/podman/podman.sock")));
    }
    sockets.push(PathBuf::from("/var/run/docker.sock"));
    sockets.push(PathBuf::from("/run/podman/podman.sock"));
    let mut seen = std::collections::HashSet::new();
    sockets.retain(|socket| seen.insert(socket.clone()));
    sockets
}

/// The owner of a path, `(uid, gid)`, unless it is root: the user a container writes a folder of the server's as.
pub(crate) fn owner_of(path: &Path) -> Option<(u32, u32)> {
    #[cfg(unix)]
    {
        use std::os::unix::fs::MetadataExt;
        let meta = std::fs::metadata(path).ok()?;
        (meta.uid() != 0).then(|| (meta.uid(), meta.gid()))
    }
    #[cfg(not(unix))]
    {
        let _ = path;
        None
    }
}

/// Every container engine that answers on this machine, in the order of [`engine_sockets`]; `runtime` is the server's, whose
/// owner is its OS user. Which engine a socket is, is asked once, since Podman takes a second to say; after that a socket that
/// takes a connection answers.
pub(crate) fn engines(runtime: &Path) -> Vec<LocalEngine> {
    let docker_host = std::env::var("DOCKER_HOST").ok();
    let runtime_dir = std::env::var("XDG_RUNTIME_DIR").ok();
    let uid = owner_of(runtime).map(|(uid, _)| uid);
    engine_sockets(docker_host.as_deref(), runtime_dir.as_deref(), uid)
        .into_iter()
        .filter_map(engine_at)
        .collect()
}

/// The engine at `socket`, when one answers there.
fn engine_at(socket: PathBuf) -> Option<LocalEngine> {
    static KNOWN: Mutex<BTreeMap<PathBuf, Engine>> = Mutex::new(BTreeMap::new());
    if !answers(&socket) {
        // another may come in its place
        lock(&KNOWN).remove(&socket);
        return None;
    }
    let known = lock(&KNOWN).get(&socket).copied();
    let engine = match known {
        Some(engine) => engine,
        None => match DockerHost::unix(&socket).engine() {
            Ok(engine) => {
                lock(&KNOWN).insert(socket.clone(), engine);
                engine
            }
            Err(err) => {
                tracing::debug!("Dev AIDE: no container engine at {}: {err}", socket.display());
                return None;
            }
        },
    };
    Some(LocalEngine {
        host: DockerHost::unix_of(&socket, engine),
        socket,
        engine,
    })
}

/// Whether something listens at `socket`.
fn answers(socket: &Path) -> bool {
    #[cfg(unix)]
    {
        std::os::unix::net::UnixStream::connect(socket).is_ok()
    }
    #[cfg(not(unix))]
    {
        socket.exists()
    }
}

/// The engine that runs `image`: the first that holds it, else the first that answers, which may pull it.
pub(crate) fn engine_for(engines: Vec<LocalEngine>, image: &str) -> Option<LocalEngine> {
    let holds = engines
        .iter()
        .position(|engine| engine.host.image(image).is_ok_and(|found| found.is_some()));
    engines.into_iter().nth(holds.unwrap_or(0))
}

/// The run `name`'s container on whichever engine has it. An engine that does not say is an error only when no other has it.
pub(crate) fn find_container(
    engines: Vec<LocalEngine>,
    name: &str,
) -> Result<Option<(LocalEngine, ContainerInfo)>, LibError> {
    let mut failed = None;
    for engine in engines {
        match engine.host.inspect(name) {
            Ok(Some(info)) => return Ok(Some((engine, info))),
            Ok(None) => {}
            Err(err) => failed = Some(err),
        }
    }
    failed.map_or(Ok(None), Err)
}

// ---- the runs this server follows ----

/// What becomes of a run while this server follows it: being made (its image pulled), running, ended, stopped past its time,
/// or failed before it started.
#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) enum Phase {
    Starting,
    Running,
    Ended,
    TimedOut,
    Failed(String),
}

/// A run this server follows, by its name: whose it is, the conversation of an agent's, and whether it was asked to stop.
pub(crate) struct Followed {
    pub user: String,
    pub conversation: Option<String>,
    pub phase: Phase,
    pub cancelled: bool,
}

pub(crate) fn followed() -> &'static Mutex<BTreeMap<String, Followed>> {
    static FOLLOWED: Mutex<BTreeMap<String, Followed>> = Mutex::new(BTreeMap::new());
    &FOLLOWED
}

/// Set the phase of run `name`, and answer whether it was asked to stop.
pub(crate) fn set_phase(name: &str, phase: Phase) -> bool {
    match lock(followed()).get_mut(name) {
        Some(run) => {
            run.phase = phase;
            run.cancelled
        }
        None => true,
    }
}

/// Whether run `name` was asked to stop.
pub(crate) fn cancelled(name: &str) -> bool {
    lock(followed()).get(name).is_none_or(|run| run.cancelled)
}

/// Stop what an agent's conversation has running in containers: the thread that follows each removes it.
#[allow(dead_code)]
pub(crate) fn stop_conversation(conversation: &str) {
    for run in lock(followed()).values_mut() {
        if run.conversation.as_deref() == Some(conversation) {
            run.cancelled = true;
        }
    }
}

/// How a run ended.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum End {
    /// By itself, with its exit code; `None` when its container is gone.
    Exited(Option<i64>),
    /// It did not end well, and something in it was killed at its memory limit.
    OutOfMemory(Option<i64>),
    /// Stopped past its time.
    TimedOut,
    /// Stopped for what it writes.
    NoRoom(NoRoom),
    /// Asked to stop: its container still runs, for the caller to remove.
    Cancelled,
}

/// Why a run was stopped for what it writes.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum NoRoom {
    /// Its folder, with the files it holds open there and took out of it, takes more than it may.
    Past,
    /// Its folder cannot be measured: it shut a folder in it, or made paths or files past what is looked through.
    Unmeasured,
    /// The disk has less free than one run may take, whoever wrote it.
    DiskFull,
}

impl std::fmt::Display for NoRoom {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str(match self {
            NoRoom::Past => "it wrote more than a run may (dev-aide agent-run-disk-mb)",
            NoRoom::Unmeasured => {
                "what it wrote cannot be measured: a folder it made cannot be listed, or a path is too long"
            }
            NoRoom::DiskFull => "this machine's disk has less free than one run may take (dev-aide agent-run-disk-mb)",
        })
    }
}

/// Whether what container `id` writes in `folder` is within `most` bytes.
fn room(folder: &Path, most: u64, id: &str) -> Result<(), NoRoom> {
    let seen = tree::folder_bytes(folder, most).ok_or(NoRoom::Unmeasured)?;
    if seen.saturating_add(folder::unlinked_bytes(folder, id)) > most {
        return Err(NoRoom::Past);
    }
    // what neither shows (a file that is only mapped) ends here at the latest
    if folder::free_bytes(folder).is_some_and(|free| free < most) {
        return Err(NoRoom::DiskFull);
    }
    Ok(())
}

/// What a run is held to while it is followed, besides its container's own limits.
pub(crate) struct Bounds<'a> {
    pub timeout: Duration,
    /// The folder it writes, and the most that may take on the disk.
    pub folder: Option<(&'a Path, u64)>,
}

/// How often a followed run's folder is measured.
const MEASURED: Duration = Duration::from_secs(2);

/// Follow container `id` of run `name` until it ends or passes its bounds, which stops it. `tick` is asked at each look,
/// and ends the run when it answers true.
pub(crate) fn follow(
    host: &DockerHost,
    id: &str,
    name: &str,
    bounds: &Bounds<'_>,
    tick: &mut dyn FnMut() -> bool,
) -> End {
    let started = Instant::now();
    let mut measured = Instant::now();
    let stop = |why: &str| {
        if let Err(err) = host.stop(id, Duration::from_secs(5)) {
            tracing::warn!("Dev AIDE: the run {name} {why} was not stopped: {err}");
        }
    };
    loop {
        if tick() {
            return End::Cancelled;
        }
        match host.inspect(id) {
            Ok(Some(info)) if info.running || info.status == "created" => {}
            Ok(Some(info)) if info.oom_killed && info.exit_code != Some(0) => return End::OutOfMemory(info.exit_code),
            Ok(info) => return End::Exited(info.and_then(|info| info.exit_code)),
            Err(err) => tracing::debug!("Dev AIDE: the run {name} was not inspected: {err}"),
        }
        if started.elapsed() > bounds.timeout {
            stop("past its time");
            return End::TimedOut;
        }
        if let Some((folder, most)) = bounds.folder {
            if measured.elapsed() >= MEASURED {
                measured = Instant::now();
                if let Err(why) = room(folder, most, id) {
                    stop("with no room left");
                    return End::NoRoom(why);
                }
            }
        }
        // a short run's end is seen soon, a long one's is not asked for all the time
        let wait = if started.elapsed() < Duration::from_secs(10) {
            200
        } else {
            1000
        };
        std::thread::sleep(Duration::from_millis(wait));
    }
}

/// `script` with a time limit of its own: a watchdog that ends every process of the container's user after `secs`, told
/// first and then killed, so a run stops by itself whatever becomes of the server that started it.
#[must_use]
pub fn with_time_limit(script: &str, secs: u64) -> String {
    let (first, rest) = script.split_once('\n').unwrap_or((script, ""));
    format!(
        "{first}\n( sleep {secs}; printf '\\n%s\\n' '== Stopped: the run went past its time ({secs} seconds)'; \
         kill -TERM -1; sleep 5; kill -KILL -1 ) &\n{rest}"
    )
}

// ---- the line ----

/// Where runs wait for a turn, first come first served: at most so many go at once on the server.
pub(crate) struct Line {
    state: Mutex<Waiting>,
    changed: Condvar,
}

struct Waiting {
    next: u64,
    waiting: VecDeque<u64>,
    running: usize,
}

/// A run's turn, given back when it is dropped.
pub(crate) struct Turn(&'static Line);

impl Drop for Turn {
    fn drop(&mut self) {
        let mut state = lock(&self.0.state);
        state.running = state.running.saturating_sub(1);
        drop(state);
        self.0.changed.notify_all();
    }
}

impl Line {
    pub(crate) const fn new() -> Self {
        Self {
            state: Mutex::new(Waiting {
                next: 0,
                waiting: VecDeque::new(),
                running: 0,
            }),
            changed: Condvar::new(),
        }
    }

    /// Wait for a turn, with at most `limit` going at once: `None` when `canceled` says so first. `waits` hears how many are
    /// before this one, at first and each time that changes; not at all when the turn is there at once. Both are called with
    /// the line free, so they may take their time, and one that panics leaves it.
    pub(crate) fn turn(
        &'static self,
        limit: usize,
        canceled: &dyn Fn() -> bool,
        waits: &mut dyn FnMut(usize),
    ) -> Option<Turn> {
        let mine = Ticket::take(self);
        let mut told = None;
        loop {
            if canceled() {
                return None;
            }
            let before = {
                let mut state = lock(&self.state);
                let before = state.waiting.iter().position(|ticket| *ticket == mine.1).unwrap_or(0);
                if before == 0 && state.running < limit.max(1) {
                    // the ticket leaves the line as it is dropped
                    state.running += 1;
                    return Some(Turn(self));
                }
                if told == Some(before) {
                    let waited = self.changed.wait_timeout(state, Duration::from_millis(250));
                    drop(waited.unwrap_or_else(std::sync::PoisonError::into_inner));
                    continue;
                }
                before
            };
            told = Some(before);
            waits(before);
        }
    }
}

/// A place in the line, left when it is dropped.
struct Ticket(&'static Line, u64);

impl Ticket {
    fn take(line: &'static Line) -> Self {
        let mut state = lock(&line.state);
        let mine = state.next;
        state.next += 1;
        state.waiting.push_back(mine);
        Self(line, mine)
    }
}

impl Drop for Ticket {
    fn drop(&mut self) {
        lock(&self.0.state).waiting.retain(|ticket| *ticket != self.1);
        self.0.changed.notify_all();
    }
}

// ---- the cleanup ----

/// Remove what runs left behind on `engines` and under `runtime`: the containers of agents' runs and the folders of any run
/// that this server does not follow (it stopped while they ran, or one was not removed), and a run in a job's image that
/// ended a day ago and whose user did not remove it. The count of containers removed. One that does not go is logged, and
/// does not keep the others.
pub(crate) fn sweep(engines: &[LocalEngine], runtime: &Path) -> usize {
    let mut removed = 0;
    let now = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map_or(0, |elapsed| i64::try_from(elapsed.as_secs()).unwrap_or(i64::MAX));
    for engine in engines {
        let listed = match engine.host.list(&own_filters(runtime, None)) {
            Ok(listed) => listed,
            Err(err) => {
                tracing::warn!("Dev AIDE: the runs left on {} were not listed: {err}", engine.name());
                continue;
            }
        };
        for container in listed {
            let name = container.labels.get(LABEL_RUN).map(String::as_str).unwrap_or_default();
            let left = if container.labels.contains_key(LABEL_CONVERSATION) {
                !lock(followed()).contains_key(name)
            } else {
                // its own watchdog stops it, and its user may read its log
                now - container.created > KEPT_ENDED
                    && engine
                        .host
                        .inspect(&container.id)
                        .is_ok_and(|info| info.is_some_and(|info| !info.running))
            };
            if !left {
                continue;
            }
            match engine.host.remove(&container.id) {
                Ok(()) => {
                    removed += 1;
                    lock(followed()).remove(name);
                }
                Err(err) => tracing::warn!("Dev AIDE: the run {name} left behind was not removed: {err}"),
            }
        }
    }
    for folder in [copies_dir(runtime), agent::runs_dir(runtime)] {
        sweep_folders(&folder);
    }
    agent::sweep_executables(runtime);
    removed
}

/// Where the copies of working trees that runs in a job's image work on are: under the runtime's `tmp`, which no root
/// reaches.
pub(crate) fn copies_dir(runtime: &Path) -> PathBuf {
    runtime.join("tmp").join("dev-aide-image")
}

/// Delete the folders of `dir` that no run of this server is named after.
pub(crate) fn sweep_folders(dir: &Path) {
    for entry in std::fs::read_dir(dir).into_iter().flatten().flatten() {
        let name = entry.file_name().to_string_lossy().to_string();
        if !lock(followed()).contains_key(&name) {
            tree::remove_folder(&entry.path());
        }
    }
}

/// Why no container of this server can write a folder the server made: it runs as root, and a container never does.
pub(crate) fn root_refusal() -> Option<String> {
    #[cfg(unix)]
    if rustix::process::geteuid().is_root() {
        return Some(
            "This server runs as root, and a container's user, which never is root, cannot write the folders it makes: \
             run the server as a user of its own"
                .into(),
        );
    }
    None
}

/// A directory under the runtime's `tmp` for the server's OS user alone.
pub(crate) fn private_dir(dir: &Path) -> Result<(), String> {
    let fault = |err: std::io::Error| format!("{}: {err}", dir.display());
    std::fs::create_dir_all(dir).map_err(fault)?;
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        std::fs::set_permissions(dir, std::fs::Permissions::from_mode(0o700)).map_err(fault)?;
    }
    Ok(())
}

/// `sweep#ContainerRuns`: the job that removes what runs left behind ([`sweep`]).
fn sweep_container_runs(
    ec: &ExecutionContext,
    _service: &ServiceInfo<'_>,
    _parameters: &Parameters,
) -> Result<Parameters, LibError> {
    let runtime = ec.factory().runtime_dir().to_path_buf();
    let removed = sweep(&engines(&runtime), &runtime);
    let mut out = Parameters::new();
    out.insert(
        "removedCount".into(),
        Value::I64(i64::try_from(removed).unwrap_or(i64::MAX)),
    );
    Ok(out)
}

/// `get#AgentContainer`: whether agents' specs and commands run in a container here, and where or why not, as far as it is
/// known; with `check`, the image is asked now ([`agent::check`]).
fn get_agent_container(
    ec: &ExecutionContext,
    _service: &ServiceInfo<'_>,
    parameters: &Parameters,
) -> Result<Parameters, LibError> {
    let context = Context::of(ec, Tier::View)?;
    let runtime = context.factory.runtime_dir();
    let mut out = Parameters::new();
    let ask = if flag(parameters, "check") {
        crate::workspace::unfenced(moqui_core::entity::fence::Effect::Process, "get#AgentContainer")?;
        agent::Ask::Again
    } else {
        agent::Ask::Never
    };
    match agent::check(&context.settings, runtime, ask) {
        Ok(image) => {
            out.insert("available".into(), Value::Bool(true));
            out.insert("engine".into(), Value::string(image.engine.name()));
            out.insert("browser".into(), Value::Bool(image.chromium.is_some()));
        }
        Err(why) => {
            out.insert("available".into(), Value::Bool(false));
            out.insert("reason".into(), Value::string(why));
        }
    }
    out.insert("image".into(), Value::string(agent::image_name(&context.settings)));
    out.insert("limits".into(), json_value(&agent::Limits::of(&context.settings)));
    Ok(out)
}

#[cfg(all(test, unix))]
#[path = "tests.rs"]
pub(crate) mod tests;
