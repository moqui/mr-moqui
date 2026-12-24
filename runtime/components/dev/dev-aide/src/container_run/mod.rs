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
//! specs and commands ([`agent`]). The container engine on this machine, the tree a run works on ([`tree`]; an agent's is its
//! [`session`]'s), the runs this server follows, following one to its end within its limits, the line runs wait in, and the cleanup. A container is the
//! CI driver's (`moqui_git::ci::driver::docker::start_local`), kept in as a pool's job is.

use std::collections::{BTreeMap, VecDeque};
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Condvar, Mutex};
use std::time::{Duration, Instant};

use moqui_core::context::{Error, ExecutionContext};
use moqui_core::native::{NativeRegistry, Parameters, ServiceInfo};
use moqui_git::ci::driver::docker::{ContainerInfo, DockerHost, Engine};
use moqui_git::ci::driver::{server_id, server_name_part, LABEL_SERVER};
use moqui_lib::error::Error as LibError;
use moqui_lib::object::Value;
use moqui_lib::sync::lock;

use self::folder::Size;
use crate::tier::Tier;
use crate::workspace::{flag, json_value, Context};

pub(crate) mod agent;
pub(crate) mod base;
mod build;
pub(crate) mod clean;
mod folder;
pub(crate) mod session;
pub(crate) mod slots;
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
    pub host: Arc<DockerHost>,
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

/// Which engine each socket was seen to be.
static KNOWN: Mutex<BTreeMap<PathBuf, Engine>> = Mutex::new(BTreeMap::new());

impl LocalEngine {
    /// Forget which engine this is, after it failed a call: a socket that systemd keeps open for a Podman that does not run
    /// takes connections too, and it is asked again before it is taken for an engine.
    fn forget(&self) {
        lock(&KNOWN).remove(&self.socket);
    }
}

/// The engine at `socket`, when one answers there.
fn engine_at(socket: PathBuf) -> Option<LocalEngine> {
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
        host: Arc::new(DockerHost::unix_of(&socket, engine)),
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
    let mut first = None;
    for engine in engines {
        match engine.host.image(image) {
            Ok(Some(_)) => return Some(engine),
            Ok(None) => first = first.or(Some(engine)),
            Err(err) => {
                tracing::warn!("Dev AIDE: {} was not asked for {image}: {err}", engine.name());
                engine.forget();
            }
        }
    }
    first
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
            Err(err) => {
                engine.forget();
                failed = Some(err);
            }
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
    /// Asked to stop.
    Cancelled,
}

impl End {
    /// Stop container `id` of run `name` when this is not an end of its own, killing it after `grace` seconds.
    pub(crate) fn stop(self, host: &DockerHost, id: &str, name: &str, grace: u64) {
        if matches!(self, End::Exited(_) | End::OutOfMemory(_)) {
            return;
        }
        if let Err(err) = host.stop(id, Duration::from_secs(grace)) {
            tracing::warn!("Dev AIDE: the run {name} ({self:?}) was not stopped: {err}");
        }
    }
}

/// Why a run was stopped for what it writes.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum NoRoom {
    /// Its folder, with the files it holds open there and took out of it, takes more than it may.
    Past,
    /// What it wrote cannot be measured: it shut a folder, or the descriptors of a process of it, or made more to look
    /// through than is looked through.
    Unmeasured,
    /// The disk has less free than one run may take, whoever wrote it.
    DiskFull,
    /// The `target` of a build takes more than it may.
    Target,
}

impl std::fmt::Display for NoRoom {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str(match self {
            NoRoom::Past => "it wrote more than a run may (dev-aide agent-run-disk-mb)",
            NoRoom::Unmeasured => {
                "what it wrote cannot be measured: a folder it made cannot be listed, a path is too long, one of its \
                 processes shuts its open files, or there is too much to look through in the time there is"
            }
            NoRoom::Target => {
                "its target took more than a build slot may, in bytes (dev-aide agent-build-target-mb) or in files, so it is \
                 emptied and the next build starts anew"
            }
            NoRoom::DiskFull => {
                "this machine's disk has less free than one run may take (dev-aide agent-run-disk-mb), or too few files left"
            }
        })
    }
}

/// What a run writes, and how much of it there may be.
#[derive(Clone, Copy)]
pub(crate) struct Writes<'a> {
    pub folder: &'a Path,
    /// The most bytes it may take on the disk, and the least that stay free there.
    pub most: u64,
}

impl Writes<'_> {
    /// Whether the disk has less free than a run may take, in bytes or in files.
    pub(crate) fn disk_full(&self) -> bool {
        folder::free_bytes(self.folder).is_some_and(|free| free < self.most)
            || folder::free_files(self.folder).is_some_and(|(free, all)| few_files(free, all))
    }

    /// Whether what container `id` wrote is within the cap, as far as it is learned by `until`: `None` when it is not.
    fn measured(&self, id: &str, until: Instant) -> Option<Result<(), NoRoom>> {
        let seen = match tree::folder_bytes(self.folder, self.most, until) {
            Size::Bytes(seen) if seen > self.most => return Some(Err(NoRoom::Past)),
            Size::Bytes(seen) => seen,
            Size::Unknown => return Some(Err(NoRoom::Unmeasured)),
            Size::Late => return None,
        };
        match folder::unlinked_bytes(self.folder, id, until) {
            Size::Bytes(held) if seen.saturating_add(held) > self.most => Some(Err(NoRoom::Past)),
            Size::Bytes(_) => Some(Ok(())),
            Size::Unknown => Some(Err(NoRoom::Unmeasured)),
            Size::Late => None,
        }
    }
}

/// Whether a disk that may have `all` files has too few left (`free`) for a run to go on: half a million, or a tenth where it
/// has few. A run makes some hundred thousand empty ones between two looks.
fn few_files(free: u64, all: u64) -> bool {
    free < (all / 10).min(500_000)
}

/// The volume a build writes, and how much it may take.
#[derive(Clone, Debug)]
pub(crate) struct Target {
    pub volume: String,
    pub most: u64,
    /// A folder on its disk, which keeps as much free as that of the run's folder does.
    pub disk: Option<PathBuf>,
    /// How many files builds made in it before.
    pub files: u64,
    /// How many its disk had left when this one began, where it has a limit.
    pub free_files: Option<u64>,
}

/// The most files a build slot may have, by how many its disk lost while it was built in: the engine counts the bytes alone, and
/// an empty file is none. A whole build of the framework makes some tens of thousands.
const TARGET_FILES: u64 = 2_000_000;

impl Target {
    /// How many files builds made in it so far, with what anyone else made on its disk while they went.
    pub(crate) fn files_now(&self) -> u64 {
        let free = self.disk.as_deref().and_then(folder::free_files);
        let (Some((free, _)), Some(before)) = (free, self.free_files) else {
            return self.files;
        };
        self.files.saturating_add(before).saturating_sub(free)
    }

    pub(crate) fn has_too_many(&self) -> bool {
        self.files_now() > TARGET_FILES
    }
}

/// How many files may still be made where `folder` is, where that has a limit.
pub(crate) fn free_files(folder: &Path) -> Option<u64> {
    folder::free_files(folder).map(|(free, _)| free)
}

/// What a run is held to while it is followed, besides its container's own limits.
pub(crate) struct Bounds<'a> {
    pub timeout: Duration,
    pub writes: Option<Writes<'a>>,
    pub target: Option<&'a Target>,
}

/// How often the engine is asked what a build's volume takes, which is work for it. Between two, the disk's free space holds.
const TARGET_MEASURED: Duration = if cfg!(test) {
    Duration::from_millis(300)
} else {
    Duration::from_secs(30)
};

/// How often a followed run's folder is measured, and how long that may take: a second time in a row that it takes longer, what
/// the run wrote is past measuring.
const MEASURED: Duration = Duration::from_secs(2);
const MEASURING: Duration = Duration::from_secs(1);
/// How long it may take for a build, which has the machine's processors busy for minutes by itself.
const MEASURING_BUILD: Duration = Duration::from_secs(15);
/// How often a followed run is looked at for Stop, its time and the disk's free space.
const LOOK: Duration = Duration::from_millis(200);

/// What the threads beside a followed run learn of it: its engine's answers, and the size of what it writes. Either may be
/// slow, or kept from ending by what the run does, so the thread that holds the run to its bounds waits for neither.
struct Learned {
    /// How long a measurement may take.
    patience: Duration,
    /// The run is followed no more: the threads end.
    over: AtomicBool,
    end: Mutex<Option<End>>,
    /// The newest line it printed.
    line: Mutex<String>,
    no_room: Mutex<Option<NoRoom>>,
    /// When the measurement that goes on now began.
    measuring: Mutex<Option<Instant>>,
}

impl Learned {
    fn new(patience: Duration) -> Self {
        Self {
            patience,
            over: AtomicBool::new(false),
            end: Mutex::default(),
            line: Mutex::default(),
            no_room: Mutex::default(),
            measuring: Mutex::default(),
        }
    }

    fn over(&self) -> bool {
        self.over.load(Ordering::Relaxed)
    }

    /// Ask the engine whether container `id` still runs, and with `lines` what it prints, until it has ended.
    fn ask(&self, host: &DockerHost, id: &str, lines: bool) {
        let started = Instant::now();
        let mut read = Instant::now();
        while !self.over() {
            match host.inspect(id) {
                Ok(Some(info)) if info.running || info.status == "created" => {}
                Ok(info) => {
                    let code = info.as_ref().and_then(|info| info.exit_code);
                    let hungry = info.is_some_and(|info| info.oom_killed) && code != Some(0);
                    *lock(&self.end) = Some(if hungry {
                        End::OutOfMemory(code)
                    } else {
                        End::Exited(code)
                    });
                    return;
                }
                Err(err) => tracing::debug!("Dev AIDE: container {id} was not inspected: {err}"),
            }
            if lines && read.elapsed() >= Duration::from_secs(1) {
                read = Instant::now();
                let newest = host.logs(id, 5).unwrap_or_default();
                if let Some(line) = newest.lines().rev().find(|line| !line.trim().is_empty()) {
                    *lock(&self.line) = line.chars().take(LINE_CHARS).collect();
                }
            }
            // a short run's end is seen soon, a long one's is not asked for all the time
            let soon = started.elapsed() < Duration::from_secs(10);
            std::thread::sleep(Duration::from_millis(if soon { 200 } else { 1000 }));
        }
    }

    /// Measure what container `id` writes, now and then, until it is past its cap.
    fn measure(&self, writes: Writes<'_>, id: &str) {
        let (mut measured, mut late) = (Instant::now(), false);
        while !self.over() {
            if measured.elapsed() < MEASURED {
                std::thread::sleep(Duration::from_millis(100));
                continue;
            }
            let now = Instant::now();
            *lock(&self.measuring) = Some(now);
            let answer = writes.measured(id, now + self.patience);
            *lock(&self.measuring) = None;
            measured = Instant::now();
            let why = match answer {
                Some(Ok(())) => {
                    late = false;
                    continue;
                }
                Some(Err(why)) => why,
                // once may be the machine's doing
                None if !late => {
                    late = true;
                    continue;
                }
                None => NoRoom::Unmeasured,
            };
            *lock(&self.no_room) = Some(why);
            return;
        }
    }

    /// Ask the engine now and then what a build's volume takes, until that is past its cap.
    fn measure_target(&self, host: &DockerHost, target: &Target) {
        let mut asked = Instant::now();
        while !self.over() {
            if asked.elapsed() < TARGET_MEASURED {
                std::thread::sleep(LOOK);
                continue;
            }
            match host.volume_sizes() {
                Ok(sizes) if sizes.get(&target.volume).is_some_and(|size| *size > target.most) => {
                    *lock(&self.no_room) = Some(NoRoom::Target);
                    return;
                }
                Ok(_) => {}
                Err(err) => tracing::debug!("Dev AIDE: what {} takes was not learned: {err}", target.volume),
            }
            asked = Instant::now();
        }
    }

    fn room(&self) -> Result<(), NoRoom> {
        // one that does not come back from the system is past measuring as well
        let stuck = lock(&self.measuring).is_some_and(|since| since.elapsed() > 3 * self.patience);
        match *lock(&self.no_room) {
            Some(why) => Err(why),
            None if stuck => Err(NoRoom::Unmeasured),
            None => Ok(()),
        }
    }
}

/// The characters of a run's newest line that are told while it runs.
const LINE_CHARS: usize = 500;

/// Tells the threads of a followed run that it is over.
struct Over(Arc<Learned>);

impl Drop for Over {
    fn drop(&mut self) {
        self.0.over.store(true, Ordering::Relaxed);
    }
}

/// [`watch`] container `id` of run `name` to its end, and stop it when that is for its bounds or asked for.
pub(crate) fn follow(
    host: &Arc<DockerHost>,
    id: &str,
    name: &str,
    bounds: &Bounds<'_>,
    stopped: &dyn Fn() -> bool,
) -> End {
    let end = watch(host, id, bounds, stopped, None);
    // what passed its time may end in its own way; one that was asked to stop, or writes too much, has no time for it
    let grace = if end == End::TimedOut && bounds.writes.is_none() {
        5
    } else {
        0
    };
    end.stop(host, id, name, grace);
    end
}

/// Watch container `id` until it ends or passes its bounds, or `stopped` says so. It stops nothing: that takes as long as
/// the engine takes to answer, and is the caller's ([`End::stop`]). `live` hears its newest line as it changes. Stop, the
/// time and the disk's free space are looked at by this thread, which waits for no answer of the engine and for no
/// measurement.
pub(crate) fn watch(
    host: &Arc<DockerHost>,
    id: &str,
    bounds: &Bounds<'_>,
    stopped: &dyn Fn() -> bool,
    mut live: Option<&mut dyn FnMut(&str)>,
) -> End {
    let started = Instant::now();
    let patience = if bounds.target.is_some() {
        MEASURING_BUILD
    } else {
        MEASURING
    };
    let learned = Over(Arc::new(Learned::new(patience)));
    {
        let (learned, host, id) = (Arc::clone(&learned.0), Arc::clone(host), id.to_string());
        let lines = live.is_some();
        std::thread::spawn(move || learned.ask(&host, &id, lines));
    }
    if let Some(Writes { folder, most }) = bounds.writes {
        let (learned, folder, id) = (Arc::clone(&learned.0), folder.to_path_buf(), id.to_string());
        std::thread::spawn(move || learned.measure(Writes { folder: &folder, most }, &id));
    }
    if let Some(target) = bounds.target {
        let (learned, host, target) = (Arc::clone(&learned.0), Arc::clone(host), target.clone());
        std::thread::spawn(move || learned.measure_target(&host, &target));
    }
    let learned = &learned.0;
    let mut told = String::new();
    loop {
        if stopped() {
            return End::Cancelled;
        }
        if let Some(end) = *lock(&learned.end) {
            return end;
        }
        if started.elapsed() > bounds.timeout {
            return End::TimedOut;
        }
        if let Some(writes) = bounds.writes {
            // nothing it does hides what is free, so this holds whatever is measured
            let disk = bounds.target.and_then(|target| target.disk.as_deref());
            let target_full = disk.is_some_and(|folder| Writes { folder, ..writes }.disk_full());
            if writes.disk_full() || target_full {
                return End::NoRoom(NoRoom::DiskFull);
            }
            if bounds.target.is_some_and(Target::has_too_many) {
                return End::NoRoom(NoRoom::Target);
            }
            if let Err(why) = learned.room() {
                return End::NoRoom(why);
            }
        }
        if let Some(live) = &mut live {
            let line = lock(&learned.line).clone();
            if line != told {
                told = line;
                live(&told);
            }
        }
        std::thread::sleep(LOOK);
    }
}

/// Whether container `id` was seen to run no more: it ended, or is gone.
pub(crate) fn seen_to_end(host: &DockerHost, id: &str) -> bool {
    let ended = |info: &ContainerInfo| {
        !info.running
            && !matches!(
                info.status.as_str(),
                "created" | "initialized" | "paused" | "restarting" | "stopping"
            )
    };
    matches!(host.inspect(id), Ok(info) if info.as_ref().is_none_or(ended))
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
    let removed = engines.iter().map(|engine| sweep_containers(engine, runtime)).sum();
    for folder in [copies_dir(runtime), agent::runs_dir(runtime)] {
        sweep_folders(&folder, engines);
    }
    agent::sweep_executables(runtime);
    removed
}

/// [`sweep`]'s containers on `engine`.
fn sweep_containers(engine: &LocalEngine, runtime: &Path) -> usize {
    let mut removed = 0;
    let now = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map_or(0, |elapsed| i64::try_from(elapsed.as_secs()).unwrap_or(i64::MAX));
    let listed = match engine.host.list(&own_filters(runtime, None)) {
        Ok(listed) => listed,
        Err(err) => {
            tracing::warn!("Dev AIDE: the runs left on {} were not listed: {err}", engine.name());
            engine.forget();
            return 0;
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
    removed
}

/// Where the copies of working trees that runs in a job's image work on are: under the runtime's `tmp`, which no root
/// reaches.
pub(crate) fn copies_dir(runtime: &Path) -> PathBuf {
    runtime.join("tmp").join("dev-aide-image")
}

/// Where it is written which container writes the run's `folder`, and on which engine: beside it, from before the container is
/// made until the folder is gone, so that a later server knows too.
fn mark_of(folder: &Path) -> PathBuf {
    let mut name = folder.file_name().unwrap_or_default().to_os_string();
    name.push(MARK);
    folder.with_file_name(name)
}

const MARK: &str = ".container";

/// Write that container `name` on the engine at `socket` writes `folder`.
pub(crate) fn mark(folder: &Path, socket: &Path, name: &str) -> Result<(), String> {
    let file = mark_of(folder);
    std::fs::write(&file, format!("{name}\n{}", socket.display())).map_err(|err| format!("{}: {err}", file.display()))
}

/// Forget which container wrote `folder`, which is gone.
fn unmark(folder: &Path) {
    let _ = std::fs::remove_file(mark_of(folder));
}

/// Whether the container that writes `folder` was seen to run no more on `engines`; one that none was made for has none.
fn written_no_more(folder: &Path, engines: &[LocalEngine]) -> bool {
    let mark = match std::fs::read_to_string(mark_of(folder)) {
        Ok(mark) => mark,
        Err(err) if err.kind() == std::io::ErrorKind::NotFound => return true,
        Err(err) => {
            tracing::warn!(
                "Dev AIDE: which container writes {} was not read, so it stays: {err}",
                folder.display()
            );
            return false;
        }
    };
    let (name, socket) = mark.split_once('\n').unwrap_or((&mark, ""));
    let Some(engine) = engines.iter().find(|engine| engine.socket == Path::new(socket)) else {
        tracing::warn!(
            "Dev AIDE: the run's folder {} stays: no container engine answers at {socket}, which has its container {name}",
            folder.display()
        );
        return false;
    };
    seen_to_end(&engine.host, name)
}

/// Delete the folders of `dir` that no run of this server is named after, but one whose container may still write it.
pub(crate) fn sweep_folders(dir: &Path, engines: &[LocalEngine]) {
    for entry in std::fs::read_dir(dir).into_iter().flatten().flatten() {
        let name = entry.file_name().to_string_lossy().to_string();
        let path = entry.path();
        if name.ends_with(MARK) {
            // of a folder that is gone
            if !path.with_file_name(name.trim_end_matches(MARK)).exists() {
                let _ = std::fs::remove_file(path);
            }
        } else if !lock(followed()).contains_key(&name) && written_no_more(&path, engines) && tree::remove_folder(&path)
        {
            unmark(&path);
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

/// `sweep#ContainerRuns`: the job that removes what runs left behind ([`sweep`]). A test run (`moqui test --serve` too) sweeps
/// nothing: the machine's engine is not a scratch one.
fn sweep_container_runs(
    ec: &ExecutionContext,
    _service: &ServiceInfo<'_>,
    _parameters: &Parameters,
) -> Result<Parameters, LibError> {
    if moqui_core::seal::test_run() {
        let mut out = Parameters::new();
        out.insert("removedCount".into(), Value::I64(0));
        return Ok(out);
    }
    let runtime = ec.factory().runtime_dir().to_path_buf();
    let engines = engines(&runtime);
    let removed = sweep(&engines, &runtime);
    let settings = crate::settings::Settings::of(ec.factory(), None);
    slots::sweep(
        &engines,
        &runtime,
        settings.agent_build.at_once,
        settings.agent_build_target_bytes(),
    );
    clean::sweep(&engines, &runtime);
    if let Some(facade) = ec.factory().entity() {
        if let Err(err) = crate::agent::specs::sweep_runs(&facade) {
            tracing::error!("Dev AIDE: the old spec runs were not deleted: {err}");
        }
    }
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
            match agent::no_builds(&context.settings, &image) {
                Some(why) => out.insert("buildReason".into(), Value::string(why)),
                None => out.insert("rust".into(), Value::string(image.rust.unwrap_or_default())),
            };
            if let Ok((now, jobs)) = agent::build_limits(&context.settings) {
                out.insert("buildMemoryMb".into(), Value::I64(now.memory_mb));
                out.insert("buildJobs".into(), Value::I64(i64::try_from(jobs).unwrap_or(1)));
            }
        }
        Err(why) => {
            out.insert("available".into(), Value::Bool(false));
            out.insert("reason".into(), Value::string(why));
        }
    }
    out.insert("image".into(), Value::string(agent::image_name(&context.settings)));
    out.insert("limits".into(), json_value(&agent::Limits::of(&context.settings)));
    out.insert("buildLimits".into(), json_value(&context.settings.agent_build));
    Ok(out)
}

#[cfg(all(test, unix))]
#[path = "tests.rs"]
pub(crate) mod tests;
