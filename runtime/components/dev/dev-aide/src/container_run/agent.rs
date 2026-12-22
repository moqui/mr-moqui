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

//! An agent's runs in a container: its component's specs and its commands, on a copy of the checkout with the session's
//! worktrees in it ([`super::tree`]), with the server's own `moqui`, or the tree's own where it was built ([`super::build`]). The agent's loop stays in the server, so the container
//! holds no model key and no login and has no network. A caller waits for its turn and makes the tree ([`AgentRun::prepare`]),
//! runs one command or more on it ([`AgentRun::run`]), reads what came of the tree, and drops it, which deletes the tree.
//!
//! The image is `podman/Containerfile.agent`'s, made on this machine on the host's own release, so the server's
//! executable runs in it; it is never pulled.

// hemp: dev-aide:process/AgentContainer
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, AtomicUsize, Ordering};
use std::sync::mpsc::{self, RecvTimeoutError};
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

use moqui_git::ci::driver::docker::{start_local, DockerHost, Hardening, LocalMount, LocalRun};
use moqui_lib::sync::lock;
use serde::Serialize;

pub(crate) use super::build::CLEAN_MOQUI;
use super::build::{self, Build, Clean, Own, Uses};
use super::clean::CleanVolume;
use super::session::{moqui_hash, Session, Unbuilt};
use super::slots::{self, Owner, Slot};
use super::tree::{Change, Made, TreeCopy};
use super::{Bounds, End, Followed, Line, LocalEngine, NoRoom, Phase, Target, Turn, Writes, LABEL_CONVERSATION};
use crate::settings::Settings;
use crate::workspace::Context;

/// An agent's run's container name starts so.
pub const NAME_PREFIX: &str = "moqui-agent-";
/// Where the tree is in the container.
pub const WORKDIR: &str = "/workspace";
/// Where the server's executable is in the container: on its `PATH`.
pub(super) const MOQUI: &str = "/usr/local/bin/moqui";
/// The image's label that says where its Chromium is, empty when it has none. It is where nothing looks for one: a server
/// that finds a browser prints PDFs with it, and it starts only in a run made for it ([`Command::browser`]).
const CHROMIUM_LABEL: &str = "moqui.agent.chromium";
/// The setting that names it to a run, as the conf's `screen-facade/pdf@chromium-path` in the environment.
const CHROMIUM_PATH: &str = "moqui_conf__screen_facade__pdf__chromium_path";
/// The image that has a `moqui` of its own, for a server whose executable is not Linux's.
const BUILD_IMAGE: &str = "localhost/moqui-build:latest";
/// Chromium's seccomp profile, which Podman reads from a file.
const SECCOMP: &str = include_str!("../../../../../../podman/chromium-seccomp.json");
/// The most the engine keeps of a run's output, and the lines read of it.
const LOG_MB: u32 = 16;
const LOG_LINES: u32 = moqui_lib::docker::MAX_LOG_LINES;

/// What an agent's run has of the processors when others want them, of everyone's 1024, and how much sooner than others it is
/// ended when the machine has no memory left.
const CPU_SHARES: i64 = 256;
const OOM_SCORE: i64 = 500;

/// How long a caller waits, once its command is over or was stopped, for the engine to say that its container is gone: one
/// that does not answer is left to the command's own thread, which goes on.
const CLEANUP: Duration = Duration::from_secs(3);

/// The line agents' runs wait in.
static RUNS: Line = Line::new();
/// The line builds wait in.
static BUILDS: Line = Line::new();
/// The line of those that run on this machine with no container.
static HOST: Line = Line::new();
/// The setting that bounds a tree, for a refusal.
const DISK_LIMIT: &str = "agent-run-disk-mb";

/// The limits of an agent's runs (the conf's `dev-aide` `agent-run-*` attributes), or of its builds (`agent-build-*`).
#[derive(Clone, Copy, Debug, PartialEq, Serialize)]
#[serde(rename_all = "camelCase")]
pub(crate) struct Limits {
    pub memory_mb: i64,
    pub cpus: f64,
    pub pids: i64,
    pub timeout_minutes: u64,
    /// The most a run's folder may take on the disk: the tree and what it writes there.
    pub disk_mb: u64,
    /// How many go at once on the server; the others wait in line.
    pub at_once: usize,
}

impl Limits {
    pub(crate) fn of(settings: &Settings) -> Self {
        settings.agent_run
    }

    pub(crate) fn timeout(&self) -> Duration {
        Duration::from_secs(self.timeout_minutes.saturating_mul(60))
    }

    pub(crate) fn disk_bytes(&self) -> u64 {
        self.disk_mb.saturating_mul(1024 * 1024)
    }
}

/// The image agents' runs are made from, on the engine that holds it, seen to run the server's `moqui`.
pub(crate) struct Image {
    pub engine: LocalEngine,
    pub name: String,
    /// The server's executable, mounted; `None` when the image has a `moqui` of the server's version.
    pub executable: Option<PathBuf>,
    /// Where its Chromium is, when it has one for browser specs.
    pub chromium: Option<String>,
    /// The version of its Rust, when it has one for builds.
    pub rust: Option<String>,
}

/// The image's name: the conf's, or where this server's executable is not Linux's, the build image.
pub(crate) fn image_name(settings: &Settings) -> String {
    if cfg!(target_os = "linux") {
        settings.agent_image.clone()
    } else {
        BUILD_IMAGE.to_string()
    }
}

pub(super) fn agent_dir(runtime: &Path) -> PathBuf {
    runtime.join("tmp").join("dev-aide-agent")
}

/// Where the runs' trees are.
pub(super) fn runs_dir(runtime: &Path) -> PathBuf {
    agent_dir(runtime).join("runs")
}

fn bin_dir(runtime: &Path) -> PathBuf {
    agent_dir(runtime).join("bin")
}

/// Why no container runs for agents here, by the conf alone.
fn turned_off(settings: &Settings) -> Option<String> {
    match settings.agent_container.as_str() {
        "true" => None,
        "" if !settings.shared => None,
        "" => Some(
            "Off on a shared dev server until an administrator turns it on (dev-aide agent-container=\"true\")".into(),
        ),
        _ => Some("Turned off (dev-aide agent-container)".into()),
    }
}

/// The image agents' runs are made from, when they run in a container here: the conf has it on, an engine holds the image,
/// and the server's `moqui` starts in it. The last takes a container, so it is asked as `ask` says.
///
/// # Errors
///
/// Why they do not, with what to do about it.
pub(crate) fn check(settings: &Settings, runtime: &Path, ask: Ask) -> Result<Image, String> {
    if let Some(why) = turned_off(settings).or_else(super::root_refusal) {
        return Err(why);
    }
    let executable = if cfg!(target_os = "linux") {
        Some(own_executable(runtime)?)
    } else {
        None
    };
    check_on(
        super::engines(runtime),
        &image_name(settings),
        &Limits::of(settings),
        ask,
        executable,
        runtime,
    )
}

/// Whether [`check`] runs a container to learn the answer.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum Ask {
    /// When it is not known yet for this image and executable.
    Once,
    /// Whatever is known.
    Again,
    /// Never: not known is an answer too.
    Never,
}

/// What [`check`] answers with [`Ask::Never`] when nothing is known yet.
pub(crate) const NOT_ASKED: &str = "Not checked yet: the first run asks it";

/// [`check`] on `engines`, with the `executable` to mount.
fn check_on(
    engines: Vec<LocalEngine>,
    name: &str,
    limits: &Limits,
    ask: Ask,
    executable: Option<PathBuf>,
    runtime: &Path,
) -> Result<Image, String> {
    /// The last image and executable asked, and what `moqui version` made of it.
    static ASKED: Mutex<Option<(String, Result<(), String>)>> = Mutex::new(None);
    if engines.is_empty() {
        return Err("Neither Podman nor Docker answers on this machine".into());
    }
    let to_make = if name == BUILD_IMAGE {
        "podman/build.sh --only-build-image"
    } else {
        "podman/build.sh --agent-image"
    };
    let engine = super::engine_for(engines, name).ok_or("No container engine answers on this machine")?;
    let found = engine
        .host
        .image(name)
        .map_err(|err| err.to_string())?
        .ok_or_else(|| format!("No image {name} on {}: make it with {to_make}", engine.name()))?;
    let label = |name: &str| found.labels.get(name).filter(|value| !value.is_empty()).cloned();
    let image = Image {
        executable,
        chromium: label(CHROMIUM_LABEL),
        rust: label(build::RUST_LABEL),
        name: name.to_string(),
        engine,
    };
    let key = format!(
        "{} {} {}",
        image.engine.socket.display(),
        found.id,
        image.executable.as_deref().unwrap_or(Path::new("")).display()
    );
    let before = lock(&ASKED)
        .clone()
        .filter(|(asked, _)| ask != Ask::Again && *asked == key);
    if before.is_none() && ask == Ask::Never {
        return Err(NOT_ASKED.into());
    }
    if let Some(copy) = image.executable.as_deref().filter(|_| ask != Ask::Never) {
        copy_executable(copy)?;
    }
    let answer = match before {
        Some((_, answer)) => answer,
        None => {
            // an engine that failed, or a start that took too long, says nothing of the image: it is asked again
            let answer = runs_moqui(&image, limits, runtime)?.map_err(|why| {
                format!(
                    "This server's moqui does not run in {name} ({why}): make the image again on this machine, {to_make}"
                )
            });
            *lock(&ASKED) = Some((key, answer.clone()));
            answer
        }
    };
    answer.map(|()| image)
}

/// Whether the server's `moqui` starts in the image: `moqui version` ends well and says this server's version, or what it
/// says in place of that.
///
/// # Errors
///
/// When it was not asked to its end.
fn runs_moqui(image: &Image, limits: &Limits, runtime: &Path) -> Result<Result<(), String>, String> {
    let name = super::run_name(NAME_PREFIX).map_err(|err| err.to_string())?;
    let followed = Arc::new(Registered::new(&name, "", ""));
    let command = Command {
        argv: &["moqui".to_string(), "version".to_string()],
        ..Command::default()
    };
    let run = container(
        image,
        &name,
        &labels(runtime, &name, "", ""),
        None,
        &command,
        limits,
        None,
        60,
    );
    let kept = Arc::clone(&followed);
    let outcome = to_its_end(
        &image.engine.host,
        run,
        Duration::from_secs(60),
        None,
        None,
        &|| super::cancelled(&name),
        &mut |_| {},
        move || drop(kept),
    )?;
    drop(followed);
    let said = outcome.output.lines().next().unwrap_or_default().trim().to_string();
    let version = concat!("moqui ", env!("CARGO_PKG_VERSION"));
    match outcome.ended {
        // what it printed may not have been read: no answer is none to keep
        Ended::Exited(code) if said.is_empty() => {
            return Err(format!("moqui said nothing in {} (it ended with {code})", image.name))
        }
        Ended::Exited(0) => {}
        Ended::Exited(_) => return Ok(Err(said)),
        ended => {
            return Err(format!(
                "Whether moqui runs in {} was not learned: {ended:?}",
                image.name
            ))
        }
    }
    let rest = said.strip_prefix(version);
    if !rest.is_some_and(|rest| !rest.starts_with(|next: char| next.is_ascii_digit() || next == '.')) {
        return Ok(Err(format!("it says {said}, and this server is {version}")));
    }
    Ok(Ok(()))
}

/// Where the copy of this server's executable is that its runs mount ([`copy_executable`]).
fn own_executable(runtime: &Path) -> Result<PathBuf, String> {
    let name = executable_name().map_err(|err| format!("this server's executable: {err}"))?;
    Ok(bin_dir(runtime).join(name))
}

/// Make the copy of this server's executable at `copy`, unless it is there. A build replaces the file on the disk while the
/// server runs, so it is made from the running process's own (`/proc/self/exe`), once for each executable.
fn copy_executable(copy: &Path) -> Result<(), String> {
    static COPYING: Mutex<()> = Mutex::new(());
    let _one = lock(&COPYING);
    if copy.is_file() {
        return Ok(());
    }
    let fault = |err: std::io::Error| format!("{}: {err}", copy.display());
    if let Some(dir) = copy.parent() {
        super::private_dir(dir)?;
    }
    let part = copy.with_extension("part");
    std::fs::copy("/proc/self/exe", &part).map_err(fault)?;
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        std::fs::set_permissions(&part, std::fs::Permissions::from_mode(0o555)).map_err(fault)?;
    }
    std::fs::rename(&part, copy).map_err(fault)
}

/// A name for the running executable that another one does not have.
fn executable_name() -> std::io::Result<String> {
    let meta = std::fs::metadata("/proc/self/exe")?;
    let modified = meta
        .modified()?
        .duration_since(std::time::UNIX_EPOCH)
        .map_or(0, |since| since.as_nanos());
    #[cfg(unix)]
    let file = {
        use std::os::unix::fs::MetadataExt;
        (meta.dev(), meta.ino())
    };
    #[cfg(not(unix))]
    let file = (0, 0);
    Ok(format!("moqui-{:x}-{:x}-{:x}-{modified:x}", file.0, file.1, meta.len()))
}

/// Delete the copies of executables that are not this server's now.
pub(super) fn sweep_executables(runtime: &Path) {
    let Ok(own) = executable_name() else {
        return;
    };
    for entry in std::fs::read_dir(bin_dir(runtime)).into_iter().flatten().flatten() {
        let name = entry.file_name().to_string_lossy().to_string();
        if name.starts_with("moqui-") && !name.starts_with(&own) {
            if let Err(err) = std::fs::remove_file(entry.path()) {
                tracing::warn!("Dev AIDE: {} was not deleted: {err}", entry.path().display());
            }
        }
    }
}

/// The file of Chromium's seccomp profile.
fn seccomp_file(runtime: &Path) -> Result<PathBuf, String> {
    let dir = bin_dir(runtime);
    let file = dir.join("chromium-seccomp.json");
    if std::fs::read_to_string(&file).is_ok_and(|text| text == SECCOMP) {
        return Ok(file);
    }
    super::private_dir(&dir)?;
    let part = dir.join(format!("chromium-seccomp.{}.part", std::process::id()));
    std::fs::write(&part, SECCOMP)
        .and_then(|()| std::fs::rename(&part, &file))
        .map_err(|err| format!("{}: {err}", file.display()))?;
    Ok(file)
}

fn labels(runtime: &Path, name: &str, user: &str, conversation: &str) -> Vec<(String, String)> {
    let mut labels = super::labels(runtime, name, user);
    labels.push((LABEL_CONVERSATION.to_string(), conversation.to_string()));
    labels
}

/// One command of a run.
#[derive(Clone, Debug, Default)]
pub(crate) struct Command<'a> {
    /// The program and its arguments, no shell between.
    pub argv: &'a [String],
    /// Where it starts: a folder of the tree, "" for its top.
    pub folder: &'a str,
    pub env: &'a [(String, String)],
    /// It starts a Chromium, as browser specs do (`moqui test-client`): only then has its container Chromium's seccomp profile
    /// and the one capability its sandbox needs, and the image's Chromium by name.
    pub browser: bool,
    /// Less time than the limit gives, when given.
    pub timeout: Option<Duration>,
}

/// The container of a command: no network, ever; the tree, when there is one, writable at [`WORKDIR`]; the server's
/// executable read only; and the limits.
#[allow(clippy::too_many_arguments)]
fn container(
    image: &Image,
    name: &str,
    labels: &[(String, String)],
    tree: Option<&Path>,
    command: &Command<'_>,
    limits: &Limits,
    seccomp: Option<PathBuf>,
    secs: u64,
) -> LocalRun {
    let mount = |source: &Path, target: &str, read_only| LocalMount {
        source: source.to_path_buf(),
        target: target.to_string(),
        read_only,
    };
    let folder = if command.folder.is_empty() {
        WORKDIR.to_string()
    } else {
        format!("{WORKDIR}/{}", command.folder)
    };
    let script = format!(
        "#!/bin/sh\ncd {} || exit 1\nexec \"$@\"\n",
        crate::local_run::quoted(&folder)
    );
    // a watchdog of the container's own a little after the server's, which says how it ended
    let mut argv = vec![
        "sh".to_string(),
        "-c".to_string(),
        super::with_time_limit(&script, secs.saturating_add(30)),
        "sh".to_string(),
    ];
    argv.extend(command.argv.iter().cloned());
    LocalRun {
        name: name.to_string(),
        image: image.name.clone(),
        pull: false,
        command: argv,
        env: command.env.to_vec(),
        labels: labels.to_vec(),
        mounts: tree
            .map(|tree| mount(tree, WORKDIR, false))
            .into_iter()
            .chain(image.executable.as_deref().map(|moqui| mount(moqui, MOQUI, true)))
            .collect(),
        user: tree.and_then(super::owner_of).map(|(uid, gid)| format!("{uid}:{gid}")),
        memory_mb: limits.memory_mb,
        cpus: limits.cpus,
        // the server and its users come first
        cpu_shares: CPU_SHARES,
        oom_score_adj: OOM_SCORE,
        pids_limit: limits.pids,
        log_mb: LOG_MB,
        file_mb: limits.disk_mb,
        network_mode: "none".to_string(),
        chromium_seccomp: seccomp,
        volumes: Vec::new(),
    }
}

/// How a command ended.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum Ended {
    Exited(i64),
    TimedOut,
    /// Stopped for what it wrote, with why.
    NoRoom(NoRoom),
    /// It, or something in it, was killed at `agent-run-memory-mb`, a build at what it was given ([`build::fitted`]).
    OutOfMemory,
    /// Stopped by the user, or with the agent's run.
    Canceled,
}

impl Ended {
    /// Why it was stopped, for the agent, with the `limit` of its time; `None` when it ended by itself.
    pub(crate) fn stopped(self, limit: Duration) -> Option<String> {
        Some(match self {
            Ended::Exited(_) => return None,
            Ended::Canceled => "stopped with the run".to_string(),
            Ended::TimedOut => format!("stopped after {} seconds", limit.as_secs()),
            Ended::OutOfMemory => {
                "stopped: it took more memory than it may (dev-aide agent-run-memory-mb; for a build \
                 agent-build-memory-mb, or less where this machine had less free)"
                    .to_string()
            }
            Ended::NoRoom(why) => format!("stopped: {why}"),
        })
    }
}

/// What came of a command.
#[derive(Clone, Debug)]
pub(crate) struct Outcome {
    pub ended: Ended,
    /// What it printed, its errors among it, the last [`LOG_LINES`] lines at most. Untrusted text.
    pub output: String,
    pub took: Duration,
}

impl Outcome {
    fn of(ended: Ended, started: Instant) -> Self {
        Self {
            ended,
            output: String::new(),
            took: started.elapsed(),
        }
    }
}

/// Removes a run's container when it is dropped, whatever ended the run.
struct Started<'a> {
    host: &'a Arc<DockerHost>,
    id: String,
    name: &'a str,
}

impl Drop for Started<'_> {
    fn drop(&mut self) {
        if let Err(err) = self.host.remove(&self.id) {
            tracing::warn!("Dev AIDE: the container of {} was not removed: {err}", self.name);
        }
    }
}

/// Start `run` and follow it to its end, held to `timeout` and to what it may write (`writes`: its folder, and the most bytes;
/// `target`, a build's volume), read what it printed and remove it, then do `after`. `live` hears its newest line as it changes.
///
/// The engine is asked by a thread of the command's own, and the caller waits for it only while there is something to wait
/// for: once the command is over or stopped, [`CLEANUP`] at most. The thread then goes on alone, so `after` holds
/// what must outlast the container.
#[allow(clippy::too_many_arguments)]
fn to_its_end(
    host: &Arc<DockerHost>,
    run: LocalRun,
    timeout: Duration,
    writes: Option<(PathBuf, u64)>,
    target: Option<Target>,
    canceled: &dyn Fn() -> bool,
    live: &mut dyn FnMut(&str),
    after: impl FnOnce() + Send + 'static,
) -> Result<Outcome, String> {
    let started = Instant::now();
    let name = run.name.clone();
    let told: Arc<Told> = Arc::default();
    let (answer, answered) = mpsc::channel();
    {
        let (host, told) = (Arc::clone(host), Arc::clone(&told));
        let work = move || {
            let writes = writes.as_ref().map(|(folder, most)| Writes { folder, most: *most });
            let bounds = Bounds {
                timeout,
                writes,
                target: target.as_ref(),
            };
            let outcome = carried_out(&host, &run, &bounds, &told, started);
            after();
            // the caller may be gone
            let _ = answer.send(outcome);
        };
        std::thread::Builder::new()
            .name("dev-aide-agent-run".into())
            .spawn(work)
            .map_err(|err| format!("the run could not start: {err}"))?;
    }
    let mut shown = String::new();
    let mut over: Option<Instant> = None;
    loop {
        match answered.recv_timeout(Duration::from_millis(100)) {
            Ok(outcome) => return outcome,
            Err(RecvTimeoutError::Disconnected) => return Err(format!("the run {name} was lost")),
            Err(RecvTimeoutError::Timeout) => {}
        }
        if canceled() {
            told.stop.store(true, Ordering::Relaxed);
        }
        let mut known = lock(&told.outcome).clone();
        if known.is_none() && told.stop.load(Ordering::Relaxed) {
            known = Some(Outcome::of(Ended::Canceled, started));
        }
        if let Some(outcome) = known {
            if over.get_or_insert_with(Instant::now).elapsed() > CLEANUP {
                tracing::warn!("Dev AIDE: the engine does not say that {name} is gone: it is left to its thread");
                return Ok(outcome);
            }
        }
        let line = lock(&told.line).clone();
        if line != shown {
            shown = line;
            live(&shown);
        }
    }
}

/// What the thread of a command and its caller tell each other.
#[derive(Default)]
struct Told {
    stop: AtomicBool,
    line: Mutex<String>,
    /// What came of it, as soon as that is known.
    outcome: Mutex<Option<Outcome>>,
}

/// [`to_its_end`]'s thread.
fn carried_out(
    host: &Arc<DockerHost>,
    run: &LocalRun,
    bounds: &Bounds<'_>,
    told: &Told,
    started: Instant,
) -> Result<Outcome, String> {
    let hardening = Hardening {
        workdir: WORKDIR.to_string(),
        // its database and its home are in memory, which the memory limit counts
        tmp_mb: u64::try_from(run.memory_mb / 2).unwrap_or(1024).max(64),
        workspace_mb: 64,
        ..Hardening::default()
    };
    let canceled = || told.stop.load(Ordering::Relaxed);
    let id = match start_local(host, run, &hardening, &canceled) {
        Ok(id) => id,
        Err(_) if canceled() => return Ok(Outcome::of(Ended::Canceled, started)),
        Err(err) => return Err(err.message().to_string()),
    };
    let made = Started {
        host,
        id,
        name: &run.name,
    };
    super::set_phase(&run.name, Phase::Running);
    let mut live = |line: &str| *lock(&told.line) = line.to_string();
    let end = super::watch(host, &made.id, bounds, &canceled, Some(&mut live));
    let ended = match end {
        End::Exited(Some(code)) => Ended::Exited(code),
        End::Exited(None) if canceled() => Ended::Canceled,
        End::Exited(None) => return Err(format!("the container of {} was removed while it ran", run.name)),
        End::OutOfMemory(_) => Ended::OutOfMemory,
        End::TimedOut => Ended::TimedOut,
        End::NoRoom(why) => Ended::NoRoom(why),
        End::Cancelled => Ended::Canceled,
    };
    let mut outcome = Outcome::of(ended, started);
    if !matches!(ended, Ended::Exited(_)) {
        *lock(&told.outcome) = Some(outcome.clone());
    }
    end.stop(host, &made.id, &run.name, 0);
    outcome.output = host.logs(&made.id, LOG_LINES).unwrap_or_else(|err| {
        tracing::warn!("Dev AIDE: what {} printed was not read: {err}", run.name);
        String::new()
    });
    *lock(&told.outcome) = Some(outcome.clone());
    Ok(outcome)
}

/// A run among those this server follows, until it is dropped.
struct Registered(String);

impl Registered {
    fn new(name: &str, user: &str, conversation: &str) -> Self {
        lock(super::followed()).insert(
            name.to_string(),
            Followed {
                user: user.to_string(),
                conversation: Some(conversation.to_string()),
                phase: Phase::Starting,
                cancelled: false,
            },
        );
        Self(name.to_string())
    }
}

impl Drop for Registered {
    fn drop(&mut self) {
        lock(super::followed()).remove(&self.0);
    }
}

/// Why a run was not prepared.
#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) enum Refused {
    /// No container runs for agents here, with what to do about it.
    Unavailable(String),
    /// Stopped while it waited.
    Canceled,
    /// The tree could not be made.
    Failed(String),
}

/// What `work` answers, unless `canceled` says so first: `work`, which may wait for an engine, then goes on alone.
fn unless_canceled<T: Send + 'static>(
    canceled: &dyn Fn() -> bool,
    work: impl FnOnce() -> T + Send + 'static,
) -> Result<T, Refused> {
    let (answer, answered) = mpsc::channel();
    std::thread::spawn(move || answer.send(work()));
    loop {
        match answered.recv_timeout(Duration::from_millis(100)) {
            Ok(answer) => return Ok(answer),
            Err(_) if canceled() => return Err(Refused::Canceled),
            Err(RecvTimeoutError::Timeout) => {}
            Err(RecvTimeoutError::Disconnected) => return Err(Refused::Failed("the engine was not asked".into())),
        }
    }
}

/// The image agents' runs are made from ([`check`]).
///
/// # Errors
///
/// That there is none, or that `canceled` said so first.
pub(crate) fn image(context: &Context, canceled: &dyn Fn() -> bool) -> Result<Image, Refused> {
    let settings = context.settings.clone();
    let runtime = context.factory.runtime_dir().to_path_buf();
    unless_canceled(canceled, move || check(&settings, &runtime, Ask::Once))?.map_err(Refused::Unavailable)
}

/// Why nothing is built in `image` here, with what to do about it; `None` when agents' builds run.
pub(crate) fn no_builds(settings: &Settings, image: &Image) -> Option<String> {
    if settings.agent_build.at_once == 0 {
        return Some("Builds are turned off (dev-aide agent-build-slots)".into());
    }
    if image.rust.is_none() {
        return Some(build::no_rust(image));
    }
    let crates = build::crates(build::cargo_home().as_deref()).err();
    crates.or_else(|| build_limits(settings).err())
}

/// The limits a build would have now, and how many jobs cargo would run.
///
/// # Errors
///
/// Why none would start.
pub(super) fn build_limits(settings: &Settings) -> Result<(Limits, usize), String> {
    build::fitted(&settings.agent_build, build::Memory::now())
}

/// When the server's `moqui` was built, by its file.
fn server_built() -> Option<std::time::SystemTime> {
    let running = if cfg!(target_os = "linux") {
        PathBuf::from("/proc/self/exe")
    } else {
        std::env::current_exe().ok()?
    };
    std::fs::metadata(running).ok()?.modified().ok()
}

/// Whose run it is.
#[derive(Clone, Copy, Debug)]
pub(crate) struct Whose<'a> {
    pub user: &'a str,
    /// The Assist conversation, "" for none.
    pub conversation: &'a str,
}

/// What a caller is told while its run is prepared.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum Progress {
    /// Runs before it in the line.
    Waits(usize),
    /// Its turn has come, and its tree is made.
    Copying,
}

/// What a run has until it and the thread of its last command are done. Dropped in this order: the tree is deleted before the
/// run is no longer followed, so no sweep meets it.
#[derive(Clone)]
struct Kept(
    Arc<TreeCopy>,
    #[allow(dead_code)] Arc<Registered>,
    #[allow(dead_code)] Arc<Turn>,
);

/// An agent's run: its turn, its image and its tree, until it is dropped.
pub(crate) struct AgentRun {
    kept: Kept,
    /// What the tree was made of.
    pub made: Made,
    pub image: Image,
    name: String,
    labels: Vec<(String, String)>,
    limits: Limits,
    runtime: PathBuf,
    commands: AtomicUsize,
    /// The build slot it has, for a build or for the `moqui` of one.
    uses: Option<Uses>,
    /// What of its tree the server's `moqui` does not have.
    pub unbuilt: Unbuilt,
    /// The most that slot may take.
    target_bytes: u64,
    /// Its last command left the tree's own `moqui` in its slot.
    built: AtomicBool,
    /// The slot of its last command is emptied, though what ended it does not say so.
    emptied: AtomicBool,
}

/// Wait for a turn of `line` and fill the tree of the run `name`.
#[allow(clippy::too_many_arguments)]
fn made_tree(
    line: &'static Line,
    at_once: usize,
    limits: &Limits,
    runtime: &Path,
    name: &str,
    whose: Whose<'_>,
    canceled: &dyn Fn() -> bool,
    progress: &mut dyn FnMut(Progress),
    fill: &mut dyn FnMut(&mut TreeCopy) -> Result<Made, String>,
) -> Result<(Kept, Made), Refused> {
    let followed = Registered::new(name, whose.user, whose.conversation);
    let stopped = || canceled() || super::cancelled(name);
    let turn = line
        .turn(at_once, &stopped, &mut |before| progress(Progress::Waits(before)))
        .ok_or(Refused::Canceled)?;
    progress(Progress::Copying);
    let dir = runs_dir(runtime);
    super::private_dir(&dir).map_err(Refused::Failed)?;
    let writes = Writes {
        folder: &dir,
        most: limits.disk_bytes(),
    };
    if writes.disk_full() {
        return Err(Refused::Failed(NoRoom::DiskFull.to_string()));
    }
    let mut tree = TreeCopy::new(dir.join(name), limits.disk_bytes(), DISK_LIMIT).map_err(Refused::Failed)?;
    let made = match fill(&mut tree) {
        Err(_) if stopped() => return Err(Refused::Canceled),
        made => made.map_err(Refused::Failed)?,
    };
    if stopped() {
        return Err(Refused::Canceled);
    }
    Ok((Kept(Arc::new(tree), Arc::new(followed), Arc::new(turn)), made))
}

/// Whether a build that ended so left its slot too large to keep, or its disk too full.
fn fills_its_slot(ended: Ended) -> bool {
    matches!(ended, Ended::NoRoom(NoRoom::Target | NoRoom::DiskFull))
}

/// A build slot for `owner`, waited for while those there are in use; `waits` is called once when that is so.
fn slot_for(
    engine: &LocalEngine,
    runtime: &Path,
    owner: Owner<'_>,
    limits: &Limits,
    stopped: &dyn Fn() -> bool,
    waits: &mut dyn FnMut(),
) -> Result<Slot, String> {
    let mut told = false;
    let mut asked: Option<Instant> = None;
    loop {
        if stopped() {
            return Err("stopped while it waited for a build slot".into());
        }
        if asked.is_none_or(|asked| asked.elapsed() > Duration::from_secs(2)) {
            if let Some(slot) = slots::take(engine, runtime, owner, limits.at_once)? {
                let folder = slot.disk.as_deref();
                let most = limits.disk_bytes();
                if folder.is_some_and(|folder| Writes { folder, most }.disk_full()) {
                    return Err(NoRoom::DiskFull.to_string());
                }
                return Ok(slot);
            }
            asked = Some(Instant::now());
            if !std::mem::replace(&mut told, true) {
                waits();
            }
        }
        std::thread::sleep(Duration::from_millis(100));
    }
}

/// A session's tree on this machine itself, for what runs with no container: one at a time on the server. The folder goes
/// when it is dropped.
pub(crate) struct HostTree {
    kept: Kept,
    pub made: Made,
}

impl HostTree {
    /// What of it the server's `moqui`, which runs on it, does not have.
    pub(crate) fn unbuilt(&self, session: &Session) -> Unbuilt {
        session.unbuilt(&self.made, self.tree(), server_built())
    }

    /// Wait for the turn and make the tree, as [`AgentRun::prepare`] does.
    ///
    /// # Errors
    ///
    /// Why there is none.
    pub(crate) fn prepare(
        context: &Context,
        session: &Session,
        whose: Whose<'_>,
        component: &str,
        canceled: &dyn Fn() -> bool,
        progress: &mut dyn FnMut(Progress),
    ) -> Result<Self, Refused> {
        let name = super::run_name(NAME_PREFIX).map_err(|err| Refused::Failed(err.to_string()))?;
        let (kept, made) = made_tree(
            &HOST,
            1,
            &Limits::of(&context.settings),
            context.factory.runtime_dir(),
            &name,
            whose,
            canceled,
            progress,
            &mut |tree| session.fill(tree, &context.git(), Some(component)),
        )?;
        Ok(Self { kept, made })
    }

    pub(crate) fn tree(&self) -> &TreeCopy {
        &self.kept.0
    }
}

/// The turn of what runs on this machine in the server's own tree, in the line of [`HostTree`]; `None` when it was stopped.
pub(crate) fn host_turn(canceled: &dyn Fn() -> bool, progress: &mut dyn FnMut(Progress)) -> Option<Turn> {
    HOST.turn(1, canceled, &mut |before| progress(Progress::Waits(before)))
}

/// What the tree of `session` for a run for `component` is made of, with nothing copied.
///
/// # Errors
///
/// Why it cannot be made.
pub(crate) fn looked_at(context: &Context, session: &Session, component: &str) -> Result<Made, String> {
    let mut tree = TreeCopy::unwritten(Limits::of(&context.settings).disk_bytes(), DISK_LIMIT);
    session.fill(&mut tree, &context.git(), Some(component))
}

impl AgentRun {
    /// Wait for a turn and make the tree of `session`, with the components a run for `component` needs, or all of them when
    /// none is named.
    ///
    /// # Errors
    ///
    /// Why there is no run.
    pub(crate) fn prepare(
        context: &Context,
        session: &Session,
        whose: Whose<'_>,
        component: Option<&str>,
        canceled: &dyn Fn() -> bool,
        progress: &mut dyn FnMut(Progress),
    ) -> Result<Self, Refused> {
        let mut run = Self::prepare_on(
            image(context, canceled)?,
            &Limits::of(&context.settings),
            context.factory.runtime_dir(),
            whose,
            canceled,
            progress,
            &mut |tree| session.fill(tree, &context.git(), component),
        )?;
        run.unbuilt = session.unbuilt(&run.made, run.tree(), server_built());
        run.uses = run.own_moqui(context, session, whose.user).map(Uses::Own);
        Ok(run)
    }

    /// The `moqui` that `user` built from the very files of this run's session, worktree or main tree, when those are not what
    /// the server's was built from.
    fn own_moqui(&self, context: &Context, session: &Session, user: &str) -> Option<Own> {
        if !self.unbuilt.any() || !slots::any_moqui(&self.runtime) {
            return None;
        }
        let moqui = session.moqui_hash(&context.git(), self.limits.disk_bytes()).ok()?;
        self.own_of(user, moqui)
    }

    /// The `moqui` of the hash `moqui` in a slot of `user`'s, with its place in the tree made.
    fn own_of(&self, user: &str, moqui: String) -> Option<Own> {
        let slot = slots::with_moqui(&self.image.engine, &self.runtime, user, &moqui)?;
        if let Err(why) = self.tree().folder(build::TARGET) {
            tracing::warn!("Dev AIDE: the tree's own moqui is not used: {why}");
            return None;
        }
        Some(Own {
            slot: Arc::new(slot),
            moqui,
        })
    }

    /// Wait for a turn and a build slot, and make the tree of `session` with all its components, for a build that starts in
    /// `folder` of it.
    ///
    /// # Errors
    ///
    /// Why there is no run; that nothing is built here, with what to do about it.
    pub(crate) fn prepare_build(
        context: &Context,
        session: &Session,
        whose: Whose<'_>,
        folder: &str,
        canceled: &dyn Fn() -> bool,
        progress: &mut dyn FnMut(Progress),
    ) -> Result<Self, Refused> {
        let image = image(context, canceled)?;
        if let Some(why) = no_builds(&context.settings, &image) {
            return Err(Refused::Unavailable(why));
        }
        let mut unbuilt = Unbuilt::default();
        let run = Self::build_on(
            image,
            &context.settings.agent_build,
            &build::Memory::now,
            context.settings.agent_build_target_bytes(),
            build::crates(build::cargo_home().as_deref()),
            context.factory.runtime_dir(),
            whose,
            &session.repository_of(folder),
            canceled,
            progress,
            &mut |tree| {
                let made = session.fill(tree, &context.git(), None)?;
                unbuilt = session.unbuilt(&made, tree, server_built());
                Ok(made)
            },
        )?;
        Ok(Self { unbuilt, ..run })
    }

    /// [`Self::prepare_build`] of the main tree `root` with the image, the limits, the machine's memory and the crates given, and
    /// the tree filled by `fill`.
    #[allow(clippy::too_many_arguments)]
    fn build_on(
        image: Image,
        limits: &Limits,
        memory: &dyn Fn() -> Option<build::Memory>,
        target_bytes: u64,
        crates: Result<Vec<LocalMount>, String>,
        runtime: &Path,
        whose: Whose<'_>,
        root: &Path,
        canceled: &dyn Fn() -> bool,
        progress: &mut dyn FnMut(Progress),
        fill: &mut dyn FnMut(&mut TreeCopy) -> Result<Made, String>,
    ) -> Result<Self, Refused> {
        if image.rust.is_none() {
            return Err(Refused::Unavailable(build::no_rust(&image)));
        }
        let crates = crates.map_err(Refused::Unavailable)?;
        let name = super::run_name(NAME_PREFIX).map_err(|err| Refused::Failed(err.to_string()))?;
        let owner = Owner { user: whose.user, root };
        let progress = std::cell::RefCell::new(progress);
        let (mut uses, mut other, mut fitted) = (None, None, *limits);
        let filled = made_tree(
            &BUILDS,
            limits.at_once,
            limits,
            runtime,
            &name,
            whose,
            canceled,
            &mut |now| (progress.borrow_mut())(now),
            &mut |tree| {
                // after the wait for its turn, which another build's memory may end with
                let (now, jobs) = build::fitted(limits, memory()).inspect_err(|why| other = Some(why.clone()))?;
                fitted = now;
                // before the tree, which is of now
                let slot = slot_for(
                    &image.engine,
                    runtime,
                    owner,
                    limits,
                    &|| canceled() || super::cancelled(&name),
                    &mut || {
                        (progress.borrow_mut())(Progress::Waits(0));
                    },
                )?;
                (progress.borrow_mut())(Progress::Copying);
                let made = fill(tree)?;
                other = build::other_rust(&image, tree);
                if let Some(why) = &other {
                    return Err(why.clone());
                }
                tree.folder(build::TARGET)?;
                let before = slot.begin()?;
                uses = Some(Uses::Build(Build {
                    stamps: tree.stamp(&before.stamps)?,
                    moqui: moqui_hash(tree),
                    stay: slot.needed(&before),
                    slot: Arc::new(slot),
                    crates: crates.clone(),
                    jobs,
                    before,
                }));
                Ok(made)
            },
        );
        let (kept, made) = match (filled, other) {
            (Err(Refused::Failed(_)), Some(why)) => return Err(Refused::Unavailable(why)),
            (filled, _) => filled?,
        };
        Ok(Self {
            uses,
            target_bytes,
            ..Self::new(kept, made, image, name, &fitted, runtime, whose)
        })
    }

    /// Wait for a build's turn and make the whole tree of `session`, for the server's own build of `moqui` with `volume` as its
    /// `target` (a clean build): the image's Rust, the host's crates and the limits of agents' builds, as theirs have, and no
    /// build slot.
    ///
    /// # Errors
    ///
    /// Why there is no run; that nothing is built here, with what to do about it.
    pub(crate) fn prepare_clean_build(
        context: &Context,
        session: &Session,
        whose: Whose<'_>,
        volume: &Arc<CleanVolume>,
        canceled: &dyn Fn() -> bool,
        progress: &mut dyn FnMut(Progress),
    ) -> Result<Self, Refused> {
        let image = image(context, canceled)?;
        if let Some(why) = no_builds(&context.settings, &image) {
            return Err(Refused::Unavailable(why));
        }
        Self::clean_build_on(
            image,
            &context.settings.agent_build,
            &build::Memory::now,
            context.settings.agent_build_target_bytes(),
            build::crates(build::cargo_home().as_deref()),
            context.factory.runtime_dir(),
            whose,
            volume,
            canceled,
            progress,
            &mut |tree| session.fill(tree, &context.git(), None),
        )
    }

    /// [`Self::prepare_clean_build`] with the image, the limits, the machine's memory and the crates given, and the tree filled by
    /// `fill`.
    #[allow(clippy::too_many_arguments)]
    fn clean_build_on(
        image: Image,
        limits: &Limits,
        memory: &dyn Fn() -> Option<build::Memory>,
        target_bytes: u64,
        crates: Result<Vec<LocalMount>, String>,
        runtime: &Path,
        whose: Whose<'_>,
        volume: &Arc<CleanVolume>,
        canceled: &dyn Fn() -> bool,
        progress: &mut dyn FnMut(Progress),
        fill: &mut dyn FnMut(&mut TreeCopy) -> Result<Made, String>,
    ) -> Result<Self, Refused> {
        if image.rust.is_none() {
            return Err(Refused::Unavailable(build::no_rust(&image)));
        }
        let crates = crates.map_err(Refused::Unavailable)?;
        let name = super::run_name(NAME_PREFIX).map_err(|err| Refused::Failed(err.to_string()))?;
        let (mut other, mut fitted, mut jobs) = (None, *limits, 1);
        let filled = made_tree(
            &BUILDS,
            limits.at_once,
            limits,
            runtime,
            &name,
            whose,
            canceled,
            progress,
            &mut |tree| {
                // after the wait for its turn, which another build's memory may end with
                (fitted, jobs) = build::fitted(limits, memory()).inspect_err(|why| other = Some(why.clone()))?;
                let made = fill(tree)?;
                other = build::other_rust(&image, tree);
                if let Some(why) = &other {
                    return Err(why.clone());
                }
                tree.folder(build::TARGET)?;
                Ok(made)
            },
        );
        let (kept, made) = match (filled, other) {
            (Err(Refused::Failed(_)), Some(why)) => return Err(Refused::Unavailable(why)),
            (filled, _) => filled?,
        };
        Ok(Self {
            uses: Some(Uses::Clean(Clean {
                volume: Arc::clone(volume),
                build: Some((crates, jobs)),
            })),
            target_bytes,
            ..Self::new(kept, made, image, name, &fitted, runtime, whose)
        })
    }

    /// Wait for a run's turn and make the tree of `session` for a run for `component`, which has the `moqui` of the clean build
    /// in `volume` ([`build::CLEAN_MOQUI`], read only) and not the server's.
    ///
    /// # Errors
    ///
    /// Why there is no run.
    pub(crate) fn prepare_clean(
        context: &Context,
        session: &Session,
        whose: Whose<'_>,
        component: &str,
        volume: &Arc<CleanVolume>,
        canceled: &dyn Fn() -> bool,
        progress: &mut dyn FnMut(Progress),
    ) -> Result<Self, Refused> {
        let mut run = Self::prepare_on(
            image(context, canceled)?,
            &Limits::of(&context.settings),
            context.factory.runtime_dir(),
            whose,
            canceled,
            progress,
            &mut |tree| {
                let made = session.fill(tree, &context.git(), Some(component))?;
                tree.folder(build::TARGET)?;
                Ok(made)
            },
        )?;
        run.uses = Some(Uses::Clean(Clean {
            volume: Arc::clone(volume),
            build: None,
        }));
        Ok(run)
    }

    fn new(
        kept: Kept,
        made: Made,
        image: Image,
        name: String,
        limits: &Limits,
        runtime: &Path,
        whose: Whose<'_>,
    ) -> Self {
        Self {
            labels: labels(runtime, &name, whose.user, whose.conversation),
            kept,
            made,
            image,
            name,
            limits: *limits,
            runtime: runtime.to_path_buf(),
            commands: AtomicUsize::new(0),
            uses: None,
            unbuilt: Unbuilt::default(),
            target_bytes: 0,
            built: AtomicBool::new(false),
            emptied: AtomicBool::new(false),
        }
    }

    /// [`Self::prepare`] with the image and the limits given, and the tree filled by `fill`.
    fn prepare_on(
        image: Image,
        limits: &Limits,
        runtime: &Path,
        whose: Whose<'_>,
        canceled: &dyn Fn() -> bool,
        progress: &mut dyn FnMut(Progress),
        fill: &mut dyn FnMut(&mut TreeCopy) -> Result<Made, String>,
    ) -> Result<Self, Refused> {
        let name = super::run_name(NAME_PREFIX).map_err(|err| Refused::Failed(err.to_string()))?;
        let (kept, made) = made_tree(
            &RUNS,
            limits.at_once,
            limits,
            runtime,
            &name,
            whose,
            canceled,
            progress,
            fill,
        )?;
        Ok(Self::new(kept, made, image, name, limits, runtime, whose))
    }

    /// Whether its commands run the `moqui` that was built from its tree, in place of the server's.
    pub(crate) fn has_own_moqui(&self) -> bool {
        matches!(self.uses, Some(Uses::Own(_)))
    }

    /// Whether its last command, a build, left the `moqui` of its tree for the runs to come.
    pub(crate) fn built_moqui(&self) -> bool {
        self.built.load(Ordering::Relaxed)
    }

    /// Whether the slot of its last command, a build, is emptied, where how that ended does not say so.
    pub(crate) fn lost_its_slot(&self) -> bool {
        self.emptied.load(Ordering::Relaxed)
    }

    /// The run's tree.
    pub(crate) fn tree(&self) -> &TreeCopy {
        &self.kept.0
    }

    /// What its commands did to the tree ([`TreeCopy::changes`]).
    ///
    /// # Errors
    ///
    /// When that is too much to look through, or a container that may write the tree was not seen to end.
    pub(crate) fn changes(&self) -> Result<Vec<Change>, String> {
        if self.tree().is_held() {
            return Err("its container was not seen to end, so its files are not read".into());
        }
        let mut changes = self.tree().changes()?;
        if matches!(self.uses, Some(Uses::Build(_))) {
            changes.retain(|change| change.path != build::MARK);
        }
        Ok(changes)
    }

    /// Run `command` on the tree in a new container, to its end, and remove the container. `live` hears its newest line.
    ///
    /// # Errors
    ///
    /// When the container did not start, the command needs a Chromium the image does not have, or the last command's
    /// container was not seen to end: it may still write the tree.
    pub(crate) fn run(
        &self,
        command: &Command<'_>,
        canceled: &dyn Fn() -> bool,
        live: &mut dyn FnMut(&str),
    ) -> Result<Outcome, String> {
        let mut env = command.env.to_vec();
        let seccomp = if command.browser {
            let chromium = self.image.chromium.clone().ok_or_else(|| {
                format!(
                    "{} has no Chromium, which browser specs need: make it with podman/build.sh --agent-image --chromium",
                    self.image.name
                )
            })?;
            env.push((CHROMIUM_PATH.to_string(), chromium));
            Some(seccomp_file(&self.runtime)?)
        } else {
            None
        };
        let argv = match &self.uses {
            Some(uses) => uses.argv(command.argv),
            None => command.argv.to_vec(),
        };
        let command = &Command {
            env: &env,
            argv: &argv,
            ..command.clone()
        };
        let timeout = command
            .timeout
            .map_or(self.limits.timeout(), |asked| asked.min(self.limits.timeout()));
        // a container's name may be taken until the engine is done removing the last one
        let name = match self.commands.fetch_add(1, Ordering::Relaxed) {
            0 => self.name.clone(),
            count => format!("{}.{}", self.name, count + 1),
        };
        let mut run = container(
            &self.image,
            &name,
            &self.labels,
            Some(&self.tree().dir),
            command,
            &self.limits,
            seccomp,
            timeout.as_secs(),
        );
        if let Some(uses) = &self.uses {
            uses.fit(&mut run);
        }
        let tree = self.tree();
        let engine = &self.image.engine;
        // the mark names one container, the one that may write the tree
        if tree.hold(true) {
            return Err("The last command's container was not seen to end, so nothing more runs on its tree".into());
        }
        if let Err(why) = super::mark(&tree.dir, &engine.socket, &name) {
            tree.hold(false);
            return Err(why);
        }
        let (kept, host) = (self.kept.clone(), Arc::clone(&engine.host));
        let slot = self.uses.as_ref().map(Uses::holder);
        let build = match &self.uses {
            Some(Uses::Build(build)) => Some(build),
            _ => None,
        };
        let target = match &self.uses {
            Some(Uses::Build(build)) => Some((&build.slot.disk, build.before.files)),
            Some(Uses::Clean(clean)) if clean.build.is_some() => Some((&clean.volume.disk, 0)),
            _ => None,
        };
        let target = target.map(|(disk, files)| Target {
            volume: self.uses.as_ref().map(Uses::volume).unwrap_or_default().to_string(),
            most: self.target_bytes,
            disk: disk.clone(),
            files,
            free_files: disk.as_deref().and_then(super::free_files),
        });
        let outcome = to_its_end(
            &engine.host,
            run,
            timeout,
            Some((tree.dir.clone(), self.limits.disk_bytes())),
            target.clone(),
            &|| canceled() || super::cancelled(&self.name),
            live,
            move || {
                if super::seen_to_end(&host, &name) {
                    kept.0.hold(false);
                }
                drop(slot);
            },
        )?;
        if let (Some(build), Some(target)) = (build, &target) {
            let changes = self.changes();
            let left = build::Left {
                marked: changes.is_ok() && tree.read(build::MARK, 64).is_ok(),
                // it may have ended before it was looked at
                spent: fills_its_slot(outcome.ended) || target.has_too_many(),
                files: target.files_now(),
            };
            let built = build.end(tree, changes.as_deref().ok(), &left);
            self.built.store(built, Ordering::Relaxed);
            let unsaid = left.spent && outcome.ended != Ended::NoRoom(NoRoom::Target);
            self.emptied.store(unsaid, Ordering::Relaxed);
        }
        Ok(outcome)
    }
}

#[cfg(all(test, unix))]
#[path = "agent_tests.rs"]
mod tests;

#[cfg(all(test, unix))]
#[path = "build_tests.rs"]
mod build_tests;
