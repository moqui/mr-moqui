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

//! The `PoC` process adapter (phase E0): [`ProcessHost`] behind the [`ComputeAdapter`] contract.
//!
//! It has no sandbox, so it reports tier `T0` and no qualification; [`super::place`] never admits it for live work.
//! It exists to run the fixtures and `EN-CONF` until the E1 adapters (`AgwhPod`, bubblewrap `AgwhLocal`) qualify.
//!
//! | Item | Rule |
//! |---|---|
//! | Journal | `<root>/journal.json`: allocations, sessions and spawns with their input digests. Written (temp file, rename) before each answer, so a lost reply replays. |
//! | Storage | `<root>/storage/<allocation>`. A mount or cwd outside it is refused. |
//! | Events | `<root>/events/<spawn>.jsonl`, one [`Event`] a line. The line count is the committed cursor. |
//! | Restart | A new adapter on the same root reads the journal. A spawn with no live handle is uncertain until [`ComputeAdapter::settle`]. |
//! | Stop proof | A live child: its exit status. A spawn from before a restart: its pid has gone, or its start time differs (the pid was used again). |

use std::collections::{BTreeMap, HashMap, HashSet};
use std::io::{BufRead, Write};
use std::path::{Path, PathBuf};
use std::sync::{Mutex, MutexGuard};
use std::time::{Duration, Instant};

use serde::{Deserialize, Serialize};
use serde_json::json;

use super::{
    facts_digest, AdapterError, Capabilities, Capacity, Collected, ComputeAdapter, Event, EventKind, ExecHandle,
    ExecSpec, HostKind, Probe, Recorded, Role, SessionHandle, SessionSpec, Stats, StopOutcome, StopProof,
    StorageHandle, StorageSpec, Tier,
};
use crate::host::{HarnessProcess, LaunchSpec, Line, ProcessHost, Recv};
use crate::support::now_millis;

/// The bytes of one spawn's event log (`compute.journal`, `event-bytes`). Later output is dropped after one
/// [`EventKind::Truncated`]; the exit is still written.
pub const MAX_EVENT_BYTES: u64 = 16 * 1024 * 1024;

/// Room kept below [`MAX_EVENT_BYTES`] for the truncation and exit events.
const EVENT_RESERVE: u64 = 1024;

/// How long [`ProcessAdapter::wait`] waits for the exit after stdout closes.
const EXIT_WAIT: Duration = Duration::from_secs(1);

#[derive(Debug, Clone, Serialize, Deserialize)]
struct AllocationRecord {
    digest: String,
    root: PathBuf,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
struct SessionRecord {
    generation: u64,
    allocation_id: String,
    digest: String,
    stopped: bool,
    /// The pids proven gone at the stop, for a replayed stop.
    stopped_pids: Vec<u32>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
enum SpawnState {
    Running,
    Ended,
    /// Running when the adapter restarted: the outcome is not known.
    Uncertain,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
struct SpawnRecord {
    session_id: String,
    generation: u64,
    digest: String,
    pid: u32,
    start_time: Option<u64>,
    state: SpawnState,
}

#[derive(Debug, Default, Serialize, Deserialize)]
struct Journal {
    allocations: BTreeMap<String, AllocationRecord>,
    sessions: BTreeMap<String, SessionRecord>,
    spawns: BTreeMap<String, SpawnRecord>,
}

struct Inner {
    journal: Journal,
    live: HashMap<String, HarnessProcess>,
    /// The committed event count of each spawn.
    cursors: HashMap<String, u64>,
    /// Spawns whose event log reached its limit.
    truncated: HashSet<String>,
}

/// Builds the launch of a spawn in place of the plain process launch: `(allocation root, session, spec)`. A
/// container adapter uses it to run each spawn through its runtime (for example `podman exec`). The launcher checks
/// the cwd itself, and the caller of [`ProcessAdapter::with_launcher`] enforces the session limits.
pub type Launcher = Box<dyn Fn(&Path, &SessionHandle, &ExecSpec) -> Result<LaunchSpec, AdapterError> + Send + Sync>;

/// The `PoC` process adapter.
pub struct ProcessAdapter {
    root: PathBuf,
    host: ProcessHost,
    max_sessions: u32,
    event_bytes: u64,
    launcher: Option<Launcher>,
    inner: Mutex<Inner>,
}

impl std::fmt::Debug for ProcessAdapter {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("ProcessAdapter")
            .field("root", &self.root)
            .finish_non_exhaustive()
    }
}

fn host_err(err: impl std::fmt::Display) -> AdapterError {
    AdapterError::Host(err.to_string())
}

/// IDs become file names: only letters, digits, `-` and `_`.
fn check_id(kind: &str, id: &str) -> Result<(), AdapterError> {
    let ok = !id.is_empty() && id.len() <= 128 && id.chars().all(|c| c.is_ascii_alphanumeric() || c == '-' || c == '_');
    if ok {
        Ok(())
    } else {
        Err(AdapterError::Refused(format!(
            "{kind} {id:?} has characters other than A-Z, a-z, 0-9, - and _"
        )))
    }
}

fn digest_of(value: &serde_json::Value) -> String {
    crate::command::command_hash(value)
}

/// `path` resolved, and inside `root`.
fn inside(root: &Path, path: &Path) -> Result<PathBuf, AdapterError> {
    let root = root.canonicalize().map_err(host_err)?;
    let full = if path.is_absolute() {
        path.to_path_buf()
    } else {
        root.join(path)
    };
    let full = full
        .canonicalize()
        .map_err(|err| AdapterError::Refused(format!("{}: {err}", path.display())))?;
    if full.starts_with(&root) {
        Ok(full)
    } else {
        Err(AdapterError::Refused(format!(
            "{} is outside the storage",
            path.display()
        )))
    }
}

/// The start time (clock ticks after boot) and state of `pid`, from `/proc/<pid>/stat`. `None` when it has gone.
fn proc_stat(pid: u32) -> Option<(u64, char)> {
    let text = std::fs::read_to_string(format!("/proc/{pid}/stat")).ok()?;
    // the command name is in parentheses and may hold spaces: split after the last ')'
    let rest = &text[text.rfind(')')? + 2..];
    let fields: Vec<&str> = rest.split(' ').collect();
    let state = fields.first()?.chars().next()?;
    // field 22 of the whole line is field 20 after the name and state
    let start = fields.get(19)?.parse().ok()?;
    Some((start, state))
}

fn start_time(pid: u32) -> Option<u64> {
    proc_stat(pid).map(|(start, _)| start)
}

/// The same process is still running: the pid is there, not a zombie, with the recorded start time.
fn alive(pid: u32, start: Option<u64>) -> bool {
    match (proc_stat(pid), start) {
        (Some((now, state)), Some(start)) => now == start && state != 'Z',
        // with no recorded start time the pid cannot be told apart from a new process: count it as running
        (Some((_, state)), None) => state != 'Z',
        (None, _) => false,
    }
}

#[cfg(unix)]
fn wait_gone(pid: u32, start: Option<u64>, grace: Duration) -> bool {
    let deadline = Instant::now() + grace;
    loop {
        if !alive(pid, start) {
            return true;
        }
        if Instant::now() >= deadline {
            return false;
        }
        std::thread::sleep(Duration::from_millis(10));
    }
}

/// Stop a process that this adapter has no handle for: SIGTERM, wait, SIGKILL, wait. Only the exact process (same
/// start time) gets a signal.
#[cfg(unix)]
fn stop_leftover(pid: u32, start: Option<u64>, grace: Duration) -> bool {
    if !alive(pid, start) {
        return true;
    }
    if start.is_none() {
        // the pid may belong to another process now: send nothing
        return false;
    }
    let Some(target) = i32::try_from(pid).ok().and_then(rustix::process::Pid::from_raw) else {
        return false;
    };
    for signal in [rustix::process::Signal::TERM, rustix::process::Signal::KILL] {
        if !alive(pid, start) {
            return true;
        }
        let _ = rustix::process::kill_process(target, signal);
        if wait_gone(pid, start, grace) {
            return true;
        }
    }
    false
}

#[cfg(not(unix))]
fn stop_leftover(_pid: u32, _start: Option<u64>, _grace: Duration) -> bool {
    false
}

fn rss_bytes(pid: u32) -> u64 {
    let Ok(text) = std::fs::read_to_string(format!("/proc/{pid}/status")) else {
        return 0;
    };
    text.lines()
        .find_map(|line| line.strip_prefix("VmRSS:"))
        .and_then(|rest| rest.split_whitespace().next())
        .and_then(|kb| kb.parse::<u64>().ok())
        .map_or(0, |kb| kb * 1024)
}

impl ProcessAdapter {
    /// Open the adapter on `root`. A journal from an earlier adapter is read; its running spawns become uncertain.
    ///
    /// # Errors
    ///
    /// When the root cannot be made or the journal cannot be read.
    pub fn open(root: impl Into<PathBuf>, max_sessions: u32) -> Result<Self, AdapterError> {
        let root = root.into();
        for dir in ["storage", "events", "logs"] {
            std::fs::create_dir_all(root.join(dir)).map_err(host_err)?;
        }
        let mut journal: Journal = match std::fs::read(root.join("journal.json")) {
            Ok(bytes) => serde_json::from_slice(&bytes).map_err(host_err)?,
            Err(err) if err.kind() == std::io::ErrorKind::NotFound => Journal::default(),
            Err(err) => return Err(host_err(err)),
        };
        let mut cursors = HashMap::new();
        let mut truncated = HashSet::new();
        for (spawn_id, spawn) in &mut journal.spawns {
            if spawn.state == SpawnState::Running {
                spawn.state = SpawnState::Uncertain;
            }
            let mut count = 0;
            if let Ok(file) = std::fs::File::open(root.join("events").join(format!("{spawn_id}.jsonl"))) {
                for line in std::io::BufReader::new(file).lines() {
                    count += 1;
                    if line.is_ok_and(|l| l.ends_with(r#""kind":"Truncated"}"#)) {
                        truncated.insert(spawn_id.clone());
                    }
                }
            }
            cursors.insert(spawn_id.clone(), count);
        }
        let host = ProcessHost::new(root.join("logs"), max_sessions as usize).with_stop_grace(Duration::from_secs(2));
        let adapter = Self {
            root,
            host,
            max_sessions,
            event_bytes: MAX_EVENT_BYTES,
            launcher: None,
            inner: Mutex::new(Inner {
                journal,
                live: HashMap::new(),
                cursors,
                truncated,
            }),
        };
        adapter.save(&adapter.lock())?;
        Ok(adapter)
    }

    /// Use another stop grace for live children (tests).
    #[must_use]
    pub fn with_stop_grace(mut self, grace: Duration) -> Self {
        self.host = self.host.with_stop_grace(grace);
        self
    }

    /// Use another event log limit (tests).
    #[must_use]
    pub fn with_event_bytes(mut self, bytes: u64) -> Self {
        self.event_bytes = bytes;
        self
    }

    /// Run each spawn through `launcher`. The caller enforces the session limits, so a session with limits is no
    /// longer refused here.
    #[must_use]
    pub fn with_launcher(mut self, launcher: Launcher) -> Self {
        self.launcher = Some(launcher);
        self
    }

    fn lock(&self) -> MutexGuard<'_, Inner> {
        self.inner.lock().unwrap_or_else(std::sync::PoisonError::into_inner)
    }

    fn save(&self, inner: &Inner) -> Result<(), AdapterError> {
        let bytes = serde_json::to_vec_pretty(&inner.journal).map_err(host_err)?;
        let temp = self.root.join("journal.json.tmp");
        // limit: host.spawn, compute.journal (one record per session and spawn)
        std::fs::write(&temp, bytes).map_err(host_err)?;
        std::fs::rename(&temp, self.root.join("journal.json")).map_err(host_err)
    }

    fn events_path(&self, spawn_id: &str) -> PathBuf {
        self.root.join("events").join(format!("{spawn_id}.jsonl"))
    }

    fn append(&self, inner: &mut Inner, spawn_id: &str, kind: EventKind) -> Result<(), AdapterError> {
        let output = matches!(kind, EventKind::Stdout(_) | EventKind::TooLong);
        if output && inner.truncated.contains(spawn_id) {
            return Ok(());
        }
        // limit: compute.journal (MAX_EVENT_BYTES)
        let mut file = std::fs::OpenOptions::new()
            .create(true)
            .append(true)
            .open(self.events_path(spawn_id))
            .map_err(host_err)?;
        let len = file.metadata().map_err(host_err)?.len();
        let cursor = inner.cursors.get(spawn_id).copied().unwrap_or(0);
        let mut line = serde_json::to_string(&Event { seq: cursor + 1, kind }).map_err(host_err)?;
        line.push('\n');
        if output && len + line.len() as u64 > self.event_bytes.saturating_sub(EVENT_RESERVE) {
            inner.truncated.insert(spawn_id.to_string());
            line = serde_json::to_string(&Event {
                seq: cursor + 1,
                kind: EventKind::Truncated,
            })
            .map_err(host_err)?;
            line.push('\n');
        }
        file.write_all(line.as_bytes()).map_err(host_err)?;
        inner.cursors.insert(spawn_id.to_string(), cursor + 1);
        Ok(())
    }

    /// Move a live spawn's output to its event file. With `wait`, block until it ends or the time is up.
    fn pump(&self, inner: &mut Inner, spawn_id: &str, wait: Option<Duration>) -> Result<(), AdapterError> {
        let deadline = wait.map(|w| Instant::now() + w);
        loop {
            let Some(process) = inner.live.get_mut(spawn_id) else {
                return Ok(());
            };
            let timeout = deadline.map_or(Duration::ZERO, |d| d.saturating_duration_since(Instant::now()));
            match process.recv(timeout) {
                Recv::Line(Line::Text(text)) => self.append(inner, spawn_id, EventKind::Stdout(text))?,
                Recv::Line(Line::TooLong) => self.append(inner, spawn_id, EventKind::TooLong)?,
                Recv::Timeout => {
                    if let Some(status) = process.try_exit() {
                        // exited with stdout still open in a grandchild: the exit is the end
                        self.ended(inner, spawn_id, status.code())?;
                    }
                    return Ok(());
                }
                Recv::Closed => {
                    let status = process.wait_exit(EXIT_WAIT);
                    if let Some(status) = status {
                        self.ended(inner, spawn_id, status.code())?;
                    }
                    return Ok(());
                }
            }
        }
    }

    fn ended(&self, inner: &mut Inner, spawn_id: &str, code: Option<i32>) -> Result<(), AdapterError> {
        inner.live.remove(spawn_id);
        self.append(inner, spawn_id, EventKind::Exit(code))?;
        if let Some(spawn) = inner.journal.spawns.get_mut(spawn_id) {
            spawn.state = SpawnState::Ended;
        }
        self.save(inner)
    }

    /// Block until `spawn_id` ends or `timeout` passes. Returns the committed cursor.
    ///
    /// # Errors
    ///
    /// A stale session or an unknown spawn.
    pub fn wait(&self, session: &SessionHandle, spawn_id: &str, timeout: Duration) -> Result<u64, AdapterError> {
        let mut inner = self.lock();
        session_of(&inner, session, true)?;
        spawn_of(&inner, session, spawn_id)?;
        self.pump(&mut inner, spawn_id, Some(timeout))?;
        Ok(inner.cursors.get(spawn_id).copied().unwrap_or(0))
    }

    /// The pid of a spawn (tests).
    #[must_use]
    pub fn pid_of(&self, spawn_id: &str) -> Option<u32> {
        self.lock().journal.spawns.get(spawn_id).map(|s| s.pid)
    }

    /// Lose the adapter like a host crash: live children keep running with no handle (tests).
    #[cfg(test)]
    pub(crate) fn crash(self) {
        let mut inner = self.lock();
        let live = std::mem::take(&mut inner.live);
        drop(inner);
        std::mem::forget(live);
    }

    /// Stop every spawn of the session. Called with the lock held.
    fn stop_session(&self, inner: &mut Inner, session_id: &str, grace: Duration) -> Result<StopOutcome, AdapterError> {
        let Some(record) = inner.journal.sessions.get(session_id).cloned() else {
            return Err(AdapterError::Unknown(session_id.to_string()));
        };
        let proof = |pids: Vec<u32>| {
            StopOutcome::Proven(StopProof {
                session_id: session_id.to_string(),
                generation: record.generation,
                allocation_id: record.allocation_id.clone(),
                method: "process-exit",
                pids,
            })
        };
        if record.stopped {
            return Ok(proof(record.stopped_pids));
        }
        let spawns: Vec<(String, SpawnRecord)> = inner
            .journal
            .spawns
            .iter()
            .filter(|(_, s)| s.session_id == session_id && s.state != SpawnState::Ended)
            .map(|(id, s)| (id.clone(), s.clone()))
            .collect();
        let mut pids = Vec::new();
        let mut left = Vec::new();
        for (spawn_id, spawn) in spawns {
            if let Some(process) = inner.live.remove(&spawn_id) {
                match process.stop() {
                    Some(status) => {
                        self.append(inner, &spawn_id, EventKind::Exit(status.code()))?;
                        pids.push(spawn.pid);
                    }
                    None => left.push(spawn.pid),
                }
            } else if stop_leftover(spawn.pid, spawn.start_time, grace) {
                self.append(inner, &spawn_id, EventKind::Lost)?;
                pids.push(spawn.pid);
            } else {
                left.push(spawn.pid);
                continue;
            }
            if let Some(record) = inner.journal.spawns.get_mut(&spawn_id) {
                record.state = SpawnState::Ended;
            }
        }
        if !left.is_empty() {
            self.save(inner)?;
            return Ok(StopOutcome::Unconfirmed(format!(
                "processes {left:?} are still running"
            )));
        }
        if let Some(record) = inner.journal.sessions.get_mut(session_id) {
            record.stopped = true;
            record.stopped_pids.clone_from(&pids);
        }
        self.save(inner)?;
        Ok(proof(pids))
    }
}

/// The session record for `handle`, checked: same generation and allocation; `stopped_ok` lets a stopped session
/// through (read and stop replay).
fn session_of<'a>(
    inner: &'a Inner,
    handle: &SessionHandle,
    stopped_ok: bool,
) -> Result<&'a SessionRecord, AdapterError> {
    let record = inner
        .journal
        .sessions
        .get(&handle.session_id)
        .ok_or_else(|| AdapterError::Unknown(handle.session_id.clone()))?;
    if handle.generation < record.generation {
        return Err(AdapterError::Stale {
            have: record.generation,
            got: handle.generation,
        });
    }
    if handle.generation > record.generation || handle.allocation_id != record.allocation_id {
        return Err(AdapterError::Unknown(format!(
            "{} generation {}",
            handle.session_id, handle.generation
        )));
    }
    if record.stopped && !stopped_ok {
        return Err(AdapterError::Refused(format!(
            "session {} is stopped",
            handle.session_id
        )));
    }
    Ok(record)
}

fn spawn_of<'a>(inner: &'a Inner, handle: &SessionHandle, spawn_id: &str) -> Result<&'a SpawnRecord, AdapterError> {
    inner
        .journal
        .spawns
        .get(spawn_id)
        .filter(|s| s.session_id == handle.session_id && s.generation == handle.generation)
        .ok_or_else(|| AdapterError::Unknown(spawn_id.to_string()))
}

impl ComputeAdapter for ProcessAdapter {
    fn probe(&self) -> Probe {
        let capabilities = Capabilities {
            tier: Tier::T0,
            roles_separate_uid: false,
            egress_enforced: false,
            memory_limit: false,
            cpu_limit: false,
            pid_limit: false,
            disk_quota: false,
            snapshot: false,
            fork: false,
            gpu: false,
            kvm: false,
            devices_android: false,
            devices_ios: false,
            arch: std::env::consts::ARCH.to_string(),
            os: std::env::consts::OS.to_string(),
        };
        let used = self.lock().journal.sessions.values().filter(|s| !s.stopped).count();
        let facts = json!({"sandbox": "none", "root": self.root.display().to_string()});
        Probe {
            host_kind: HostKind::Local,
            facts_digest: facts_digest(HostKind::Local, &capabilities, &facts),
            capabilities,
            capacity: Capacity {
                sessions_max: self.max_sessions,
                sessions_used: u32::try_from(used).unwrap_or(u32::MAX),
            },
            qualification_id: None,
            probed_at_ms: now_millis(),
        }
    }

    fn prepare(&self, spec: &StorageSpec) -> Result<StorageHandle, AdapterError> {
        check_id("allocation", &spec.allocation_id)?;
        let digest = digest_of(&serde_json::to_value(spec).map_err(host_err)?);
        let mut inner = self.lock();
        if let Some(found) = inner.journal.allocations.get(&spec.allocation_id) {
            if found.digest != digest {
                return Err(AdapterError::Changed(spec.allocation_id.clone()));
            }
            return Ok(StorageHandle {
                allocation_id: spec.allocation_id.clone(),
                root: found.root.clone(),
            });
        }
        let root = self.root.join("storage").join(&spec.allocation_id);
        std::fs::create_dir_all(&root).map_err(host_err)?;
        inner.journal.allocations.insert(
            spec.allocation_id.clone(),
            AllocationRecord {
                digest,
                root: root.clone(),
            },
        );
        self.save(&inner)?;
        Ok(StorageHandle {
            allocation_id: spec.allocation_id.clone(),
            root,
        })
    }

    fn start(
        &self,
        session_id: &str,
        generation: u64,
        storage: &StorageHandle,
        spec: &SessionSpec,
    ) -> Result<SessionHandle, AdapterError> {
        check_id("session", session_id)?;
        let mut inner = self.lock();
        let allocation = inner
            .journal
            .allocations
            .get(&storage.allocation_id)
            .filter(|a| a.root == storage.root)
            .ok_or_else(|| AdapterError::Unknown(storage.allocation_id.clone()))?;
        for mount in &spec.mounts {
            inside(&allocation.root, mount)?;
        }
        // this adapter enforces no limit and no egress: a session that needs one is refused (plan 15 §1.1)
        let limits = &spec.limits;
        if self.launcher.is_none()
            && (limits.memory_bytes.is_some()
                || limits.cpu_millis.is_some()
                || limits.pids.is_some()
                || limits.disk_bytes.is_some())
        {
            return Err(AdapterError::Refused(
                "the process adapter cannot enforce limits".into(),
            ));
        }
        if spec.egress_required {
            return Err(AdapterError::Refused(
                "the process adapter cannot enforce egress".into(),
            ));
        }
        let digest = digest_of(&json!({
            "allocation": storage.allocation_id,
            "spec": serde_json::to_value(spec).map_err(host_err)?,
        }));
        let handle = SessionHandle {
            session_id: session_id.to_string(),
            generation,
            allocation_id: storage.allocation_id.clone(),
        };
        if let Some(found) = inner.journal.sessions.get(session_id) {
            if generation < found.generation {
                return Err(AdapterError::Stale {
                    have: found.generation,
                    got: generation,
                });
            }
            if generation == found.generation {
                return if found.digest == digest && found.allocation_id == storage.allocation_id {
                    Ok(handle)
                } else {
                    Err(AdapterError::Changed(format!("{session_id} generation {generation}")))
                };
            }
            if !found.stopped {
                return Err(AdapterError::Refused(format!(
                    "generation {} of {session_id} has no stop proof",
                    found.generation
                )));
            }
        }
        inner.journal.sessions.insert(
            session_id.to_string(),
            SessionRecord {
                generation,
                allocation_id: storage.allocation_id.clone(),
                digest,
                stopped: false,
                stopped_pids: Vec::new(),
            },
        );
        self.save(&inner)?;
        Ok(handle)
    }

    fn exec(&self, session: &SessionHandle, spec: &ExecSpec) -> Result<ExecHandle, AdapterError> {
        check_id("spawn", &spec.spawn_id)?;
        let digest = spec.digest();
        let mut inner = self.lock();
        let record = session_of(&inner, session, false)?.clone();
        if let Some(found) = inner.journal.spawns.get(&spec.spawn_id) {
            if found.digest != digest
                || found.session_id != session.session_id
                || found.generation != session.generation
            {
                return Err(AdapterError::Changed(spec.spawn_id.clone()));
            }
            return Ok(ExecHandle {
                spawn_id: spec.spawn_id.clone(),
                cursor: inner.cursors.get(&spec.spawn_id).copied().unwrap_or(0),
            });
        }
        if let Some((id, _)) = inner
            .journal
            .spawns
            .iter()
            .find(|(_, s)| s.session_id == session.session_id && s.state == SpawnState::Uncertain)
        {
            return Err(AdapterError::Unsettled(id.clone()));
        }
        if spec.role == Role::Runner {
            return Err(AdapterError::Refused("exec runs the agent and work roles only".into()));
        }
        let Some((program, args)) = spec.argv.split_first() else {
            return Err(AdapterError::Refused("argv is empty".into()));
        };
        let root = inner
            .journal
            .allocations
            .get(&record.allocation_id)
            .map(|a| a.root.clone())
            .ok_or_else(|| AdapterError::Unknown(record.allocation_id.clone()))?;
        let launch = match &self.launcher {
            Some(launcher) => launcher(&root, session, spec)?,
            None => LaunchSpec {
                program: PathBuf::from(program),
                args: args.to_vec(),
                cwd: inside(&root, &spec.cwd)?,
                env: spec.env.clone(),
                pass_env: vec![],
            },
        };
        let process = self.host.spawn(&launch, &spec.spawn_id).map_err(host_err)?;
        let pid = process.pid();
        inner.journal.spawns.insert(
            spec.spawn_id.clone(),
            SpawnRecord {
                session_id: session.session_id.clone(),
                generation: session.generation,
                digest,
                pid,
                start_time: start_time(pid),
                state: SpawnState::Running,
            },
        );
        inner.live.insert(spec.spawn_id.clone(), process);
        inner.cursors.insert(spec.spawn_id.clone(), 0);
        self.save(&inner)?;
        Ok(ExecHandle {
            spawn_id: spec.spawn_id.clone(),
            cursor: 0,
        })
    }

    fn read(&self, session: &SessionHandle, spawn_id: &str, after: u64) -> Result<Vec<Event>, AdapterError> {
        let mut inner = self.lock();
        session_of(&inner, session, true)?;
        spawn_of(&inner, session, spawn_id)?;
        self.pump(&mut inner, spawn_id, None)?;
        let committed = inner.cursors.get(spawn_id).copied().unwrap_or(0);
        if after > committed {
            return Err(AdapterError::Refused(format!(
                "cursor {after} is past the committed end {committed}"
            )));
        }
        let file = match std::fs::File::open(self.events_path(spawn_id)) {
            Ok(file) => file,
            Err(err) if err.kind() == std::io::ErrorKind::NotFound => return Ok(Vec::new()),
            Err(err) => return Err(host_err(err)),
        };
        let mut events = Vec::new();
        for line in std::io::BufReader::new(file).lines() {
            let event: Event = serde_json::from_str(&line.map_err(host_err)?).map_err(host_err)?;
            if event.seq > after {
                events.push(event);
            }
        }
        Ok(events)
    }

    fn settle(&self, session: &SessionHandle, spawn_id: &str) -> Result<(), AdapterError> {
        let mut inner = self.lock();
        session_of(&inner, session, true)?;
        let spawn = spawn_of(&inner, session, spawn_id)?.clone();
        match spawn.state {
            SpawnState::Ended => Ok(()),
            SpawnState::Running => {
                if let Some(process) = inner.live.remove(spawn_id) {
                    let code = process.stop().and_then(|s| s.code());
                    self.ended(&mut inner, spawn_id, code)?;
                }
                Ok(())
            }
            SpawnState::Uncertain => {
                let grace = Duration::from_secs(2);
                if !stop_leftover(spawn.pid, spawn.start_time, grace) {
                    return Err(AdapterError::Host(format!("process {} is still running", spawn.pid)));
                }
                self.append(&mut inner, spawn_id, EventKind::Lost)?;
                if let Some(record) = inner.journal.spawns.get_mut(spawn_id) {
                    record.state = SpawnState::Ended;
                }
                self.save(&inner)
            }
        }
    }

    fn stats(&self, session: &SessionHandle) -> Result<Stats, AdapterError> {
        let inner = self.lock();
        session_of(&inner, session, true)?;
        let mut stats = Stats::default();
        for spawn in inner.journal.spawns.values() {
            if spawn.session_id == session.session_id
                && spawn.state != SpawnState::Ended
                && alive(spawn.pid, spawn.start_time)
            {
                stats.running += 1;
                stats.rss_bytes += rss_bytes(spawn.pid);
            }
        }
        Ok(stats)
    }

    fn stop(&self, session: &SessionHandle, grace: Duration) -> Result<StopOutcome, AdapterError> {
        let mut inner = self.lock();
        session_of(&inner, session, true)?;
        self.stop_session(&mut inner, &session.session_id, grace)
    }

    fn collect(&self, recorded: &[Recorded]) -> Vec<Collected> {
        let grace = Duration::from_secs(2);
        let mut inner = self.lock();
        let mut out = Vec::new();
        let known: Vec<String> = inner.journal.allocations.keys().cloned().collect();
        for allocation_id in &known {
            let record = recorded.iter().find(|r| &r.allocation_id == allocation_id);
            let sessions: Vec<(String, u64)> = inner
                .journal
                .sessions
                .iter()
                .filter(|(_, s)| &s.allocation_id == allocation_id && !s.stopped)
                .map(|(id, s)| (id.clone(), s.generation))
                .collect();
            let mut held = false;
            for (session_id, generation) in sessions {
                // the live recorded generation keeps running; every other one is fenced
                if record.is_some_and(|r| r.generation == Some(generation)) {
                    continue;
                }
                match self.stop_session(&mut inner, &session_id, grace) {
                    Ok(StopOutcome::Proven(_)) => {}
                    _ => held = true,
                }
            }
            if held {
                out.push(Collected::Quarantined(allocation_id.clone()));
                continue;
            }
            if record.is_none() {
                let root = inner.journal.allocations.get(allocation_id).map(|a| a.root.clone());
                if let Some(root) = root {
                    let _ = std::fs::remove_dir_all(root);
                }
                inner.journal.allocations.remove(allocation_id);
                let gone: Vec<String> = inner
                    .journal
                    .sessions
                    .iter()
                    .filter(|(_, s)| &s.allocation_id == allocation_id)
                    .map(|(id, _)| id.clone())
                    .collect();
                for session_id in gone {
                    inner.journal.sessions.remove(&session_id);
                    let spawns: Vec<String> = inner
                        .journal
                        .spawns
                        .iter()
                        .filter(|(_, s)| s.session_id == session_id)
                        .map(|(id, _)| id.clone())
                        .collect();
                    for spawn_id in spawns {
                        inner.journal.spawns.remove(&spawn_id);
                        inner.cursors.remove(&spawn_id);
                        inner.truncated.remove(&spawn_id);
                        let _ = std::fs::remove_file(self.events_path(&spawn_id));
                    }
                }
                out.push(Collected::Removed(allocation_id.clone()));
            }
        }
        for record in recorded {
            if !inner.journal.allocations.contains_key(&record.allocation_id) {
                out.push(Collected::Absent(record.allocation_id.clone()));
            }
        }
        // storage directories with no journal entry: left by a crash between mkdir and the journal write
        if let Ok(entries) = std::fs::read_dir(self.root.join("storage")) {
            for entry in entries.flatten() {
                let name = entry.file_name().to_string_lossy().to_string();
                if !inner.journal.allocations.contains_key(&name) {
                    let _ = std::fs::remove_dir_all(entry.path());
                    out.push(Collected::Removed(name));
                }
            }
        }
        if let Err(err) = self.save(&inner) {
            tracing::warn!("agent code: the compute journal was not written after collect: {err}");
        }
        out
    }
}
