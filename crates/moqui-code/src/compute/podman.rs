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

//! The rootless Podman adapter (`AgwhPod`, plan 15 §1 and §2, phase E1). Each role of a session is one container.
//! The spawns run through `podman exec`; the event log, replay and reattach are the [`ProcessAdapter`] rules.
//!
//! | Item | Rule |
//! |---|---|
//! | Containers | `mq-<session>-g<generation>-<role>` for the agent and work roles, with labels for the pool, allocation, session, generation and role. |
//! | Role UIDs | Each allocation gets a slot of the subordinate ID range. In the slot, the agent and work roles map to their own ID blocks, so the two roles of one session, and the roles of two sessions, have different host UIDs. |
//! | Workspace | `<root>/storage/<allocation>`, owned by the slot's shared group (container GID 1003), mode `2770`. Both roles write it through that group (umask `0007`). |
//! | Isolation | `--network none`, a read-only root, all capabilities dropped, `no-new-privileges`, one PID namespace per role. |
//! | Limits | Memory, CPU and PIDs through the container cgroup. A disk limit or D4 egress is refused. |
//! | Stop proof | `oci-removed`: each role container is removed, `podman container exists` says it is gone and its cgroup directory is absent. |
//! | Collect | Containers of the pool whose allocation and generation are not the recorded live one are removed with proof. Storage of a removed allocation goes through `podman unshare`, because the roles own its files. |
//!
//! The adapter reports tier `T2` and no qualification until `EN-TIER` passes on the host, so [`super::place`] does
//! not admit it for live work yet.

use std::collections::BTreeMap;
use std::io::Read;
use std::path::{Component, Path, PathBuf};
use std::process::{Command, Stdio};
use std::sync::{Arc, Mutex, MutexGuard};
use std::time::Duration;

use serde::{Deserialize, Serialize};
use serde_json::json;

use super::process::ProcessAdapter;
use super::{
    facts_digest, AdapterError, Capabilities, Capacity, Collected, ComputeAdapter, Event, ExecHandle, ExecSpec,
    HostKind, Probe, Recorded, Role, SessionHandle, SessionSpec, Stats, StopOutcome, StopProof, StorageHandle,
    StorageSpec, Tier,
};
use crate::host::LaunchSpec;
use crate::support::now_millis;

/// The bytes read from one `podman` call's stdout and stderr (`podman.call`, `podman-output-bytes`).
pub const MAX_OUTPUT: u64 = 1024 * 1024;

/// The lowest Podman major version the adapter accepts.
pub const MIN_MAJOR: u32 = 5;

/// The container UID of the agent role.
pub const AGENT_UID: u32 = 1001;
/// The container UID of the work role.
pub const WORK_UID: u32 = 1002;
/// The container GID of the shared workspace group.
pub const SHARED_GID: u32 = 1003;

/// Container IDs `0..ROLE_IDS` of a role are mapped; `65534` (nobody) maps to the next ID.
const ROLE_IDS: u32 = 2048;
/// One role block: the mapped IDs and nobody.
const ROLE_BLOCK: u32 = ROLE_IDS + 1;
/// One slot: the agent block, the work block and the shared group.
const SLOT_IDS: u32 = 2 * ROLE_BLOCK + 1;

/// The PID limit of a role container when the session asks for none.
pub const DEFAULT_PIDS: u32 = 1024;

/// The workspace path in each role container.
const WORK: &str = "/work";

fn host_err(err: impl std::fmt::Display) -> AdapterError {
    AdapterError::Host(err.to_string())
}

/// The settings of one Podman pool.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct PodmanConfig {
    /// The `podman` binary.
    pub bin: PathBuf,
    /// The pool ID; containers carry it in the `moqui.pool` label.
    pub pool: String,
    /// The role image, pinned by digest in production.
    pub image: String,
    /// The command that keeps a role container running.
    pub idle_argv: Vec<String>,
    pub max_sessions: u32,
}

impl PodmanConfig {
    #[must_use]
    pub fn new(pool: &str, image: &str) -> Self {
        Self {
            bin: PathBuf::from("podman"),
            pool: pool.to_string(),
            image: image.to_string(),
            idle_argv: vec!["sleep".into(), "infinity".into()],
            max_sessions: 8,
        }
    }
}

/// One `podman` binary with capped output.
#[derive(Debug, Clone)]
struct Podman {
    bin: PathBuf,
}

impl Podman {
    fn run(&self, args: &[String]) -> Result<(bool, String, String), AdapterError> {
        // limit: podman.call (one podman per call; stdout and stderr capped at MAX_OUTPUT)
        let mut command = Command::new(&self.bin);
        // a clean environment: no ambient credentials
        moqui_lib::env::limit_child_env(&mut command, PODMAN_ENV);
        command.env("TMPDIR", PODMAN_TMPDIR);
        let mut child = command
            .args(args)
            .stdin(Stdio::null())
            .stdout(Stdio::piped())
            .stderr(Stdio::piped())
            .spawn()
            .map_err(|err| AdapterError::Host(format!("podman: {err}")))?;
        let mut stderr = child.stderr.take();
        // limit: podman.call (stderr reader of the podman above, capped at MAX_OUTPUT)
        let errors = std::thread::spawn(move || {
            let mut text = String::new();
            if let Some(pipe) = stderr.as_mut() {
                let _ = pipe.take(MAX_OUTPUT).read_to_string(&mut text);
            }
            text
        });
        let mut out = Vec::new();
        if let Some(pipe) = child.stdout.take() {
            pipe.take(MAX_OUTPUT).read_to_end(&mut out).map_err(host_err)?;
        }
        let status = child.wait().map_err(host_err)?;
        let err = errors.join().unwrap_or_default();
        Ok((status.success(), String::from_utf8_lossy(&out).into_owned(), err))
    }

    fn ok(&self, args: &[String]) -> Result<String, AdapterError> {
        match self.run(args)? {
            (true, out, _) => Ok(out),
            (false, _, err) => Err(AdapterError::Host(format!("podman {}: {}", args.join(" "), err.trim()))),
        }
    }

    fn exists(&self, name: &str) -> Result<bool, AdapterError> {
        match self.run(&strings(&["container", "exists", name]))? {
            (true, _, _) => Ok(true),
            (false, _, err) if err.trim().is_empty() => Ok(false),
            (false, _, err) => Err(AdapterError::Host(err.trim().to_string())),
        }
    }

    /// `(running, pid, cgroup path, OOM killed)` of a container.
    fn inspect(&self, name: &str) -> Result<(bool, u32, String, bool), AdapterError> {
        let out = self.ok(&strings(&[
            "inspect",
            "--format",
            "{{.State.Running}} {{.State.Pid}} {{.State.OOMKilled}} {{.State.CgroupPath}}",
            name,
        ]))?;
        let mut parts = out.trim().splitn(4, ' ');
        let running = parts.next() == Some("true");
        let pid = parts.next().and_then(|p| p.parse().ok()).unwrap_or(0);
        let oom = parts.next() == Some("true");
        let cgroup = parts.next().unwrap_or("").to_string();
        Ok((running, pid, cgroup, oom))
    }

    /// Remove a container and prove it gone: absent for Podman, and its cgroup directory absent.
    fn remove(&self, name: &str, cgroup: &str, grace: Duration) -> Result<bool, AdapterError> {
        let secs = grace.as_secs().max(1).to_string();
        let _ = self.run(&strings(&["rm", "--force", "--ignore", "--time", &secs, name]))?;
        if self.exists(name)? {
            return Ok(false);
        }
        Ok(cgroup.is_empty() || !cgroup_dir(cgroup).exists())
    }
}

/// The names of the server's environment that `podman` gets besides `PATH`, `HOME` and the locale.
const PODMAN_ENV: &[&str] = &["XDG_RUNTIME_DIR", "CONTAINERS_*"];

/// `TMPDIR` of every `podman` call. crun makes an intermediate mount point there, and the container's user namespace
/// must reach it, so a private server `TMPDIR` (for example under the home directory) cannot be used.
const PODMAN_TMPDIR: &str = "/tmp";

fn strings(args: &[&str]) -> Vec<String> {
    args.iter().map(|a| (*a).to_string()).collect()
}

fn cgroup_dir(cgroup: &str) -> PathBuf {
    Path::new("/sys/fs/cgroup").join(cgroup.trim_start_matches('/'))
}

fn read_u64(path: &Path) -> u64 {
    std::fs::read_to_string(path)
        .ok()
        .and_then(|t| t.trim().parse().ok())
        .unwrap_or(0)
}

fn oom_kills(cgroup: &str) -> u32 {
    std::fs::read_to_string(cgroup_dir(cgroup).join("memory.events"))
        .ok()
        .and_then(|t| {
            t.lines()
                .find_map(|l| l.strip_prefix("oom_kill "))
                .and_then(|n| n.trim().parse().ok())
        })
        .unwrap_or(0)
}

/// The facts of `podman info` that the adapter needs.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize)]
pub struct HostFacts {
    pub version: String,
    pub rootless: bool,
    pub cgroup_v2: bool,
    pub controllers: Vec<String>,
    /// Subordinate UIDs and GIDs mapped after the user's own ID (the smaller of the two).
    pub sub_ids: u32,
}

impl HostFacts {
    /// Read the facts from `podman info --format json` output.
    #[must_use]
    pub fn parse(info: &serde_json::Value) -> Self {
        let host = &info["host"];
        let sub = |map: &str| -> u32 {
            host["idMappings"][map]
                .as_array()
                .map(|entries| {
                    entries
                        .iter()
                        .filter(|e| e["container_id"].as_u64().is_some_and(|c| c >= 1))
                        .filter_map(|e| e["size"].as_u64())
                        .sum::<u64>()
                })
                .map_or(0, |n| u32::try_from(n).unwrap_or(u32::MAX))
        };
        Self {
            version: info["version"]["Version"].as_str().unwrap_or("").to_string(),
            rootless: host["security"]["rootless"].as_bool().unwrap_or(false),
            cgroup_v2: host["cgroupVersion"].as_str() == Some("v2"),
            controllers: host["cgroupControllers"]
                .as_array()
                .map(|a| a.iter().filter_map(|c| c.as_str().map(str::to_string)).collect())
                .unwrap_or_default(),
            sub_ids: sub("uidmap").min(sub("gidmap")),
        }
    }

    fn has(&self, controller: &str) -> bool {
        self.controllers.iter().any(|c| c == controller)
    }

    fn major(&self) -> u32 {
        self.version.split('.').next().and_then(|m| m.parse().ok()).unwrap_or(0)
    }

    /// Why the host cannot run role containers, or `None`.
    #[must_use]
    pub fn refusal(&self) -> Option<String> {
        if self.major() < MIN_MAJOR {
            return Some(format!("podman {} is older than {MIN_MAJOR}", self.version));
        }
        if !self.rootless {
            return Some("podman is not rootless".into());
        }
        if !self.cgroup_v2 || !self.has("memory") || !self.has("pids") || !self.has("cpu") {
            return Some("cgroup v2 with the memory, pids and cpu controllers is required".into());
        }
        if self.slots() == 0 {
            return Some(format!("{} subordinate IDs hold no slot of {SLOT_IDS}", self.sub_ids));
        }
        None
    }

    /// The allocation slots the subordinate range holds.
    #[must_use]
    pub const fn slots(&self) -> u32 {
        self.sub_ids / SLOT_IDS
    }
}

/// The intermediate IDs (in `podman unshare`) of one allocation slot. Intermediate ID 0 is the user.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Slot(pub u32);

impl Slot {
    const fn agent_base(self) -> u32 {
        1 + self.0 * SLOT_IDS
    }

    const fn base(self, role: Role) -> u32 {
        match role {
            Role::Work => self.agent_base() + ROLE_BLOCK,
            _ => self.agent_base(),
        }
    }

    /// The intermediate GID of the shared workspace group.
    #[must_use]
    pub const fn shared(self) -> u32 {
        self.agent_base() + 2 * ROLE_BLOCK
    }

    /// The `--uidmap` and `--gidmap` flags of a role container.
    #[must_use]
    pub fn id_flags(self, role: Role) -> Vec<String> {
        let base = self.base(role);
        let nobody = base + ROLE_IDS;
        let after = SHARED_GID + 1;
        vec![
            format!("--uidmap=0:{base}:{ROLE_IDS}"),
            format!("--uidmap=65534:{nobody}:1"),
            format!("--gidmap=0:{base}:{SHARED_GID}"),
            format!("--gidmap={SHARED_GID}:{}:1", self.shared()),
            format!("--gidmap={after}:{}:{}", base + after, ROLE_IDS - after),
            format!("--gidmap=65534:{nobody}:1"),
        ]
    }
}

const fn role_uid(role: Role) -> u32 {
    match role {
        Role::Work => WORK_UID,
        _ => AGENT_UID,
    }
}

const fn role_name(role: Role) -> &'static str {
    match role {
        Role::Runner => "runner",
        Role::Agent => "agent",
        Role::Work => "work",
    }
}

const ROLES: [Role; 2] = [Role::Agent, Role::Work];

/// The container of one role of one session generation.
#[must_use]
pub fn container_name(session_id: &str, generation: u64, role: Role) -> String {
    format!("mq-{session_id}-g{generation}-{}", role_name(role))
}

/// `path` as a container path under the mounts: lexical, no `..`, inside the storage root.
fn container_path(root: &Path, mounts: &[PathBuf], path: &Path) -> Result<String, AdapterError> {
    let full = if path.is_absolute() {
        path.to_path_buf()
    } else {
        root.join(path)
    };
    if full.components().any(|c| matches!(c, Component::ParentDir)) {
        return Err(AdapterError::Refused(format!("{} has ..", path.display())));
    }
    let rel = full
        .strip_prefix(root)
        .map_err(|_| AdapterError::Refused(format!("{} is outside the storage", path.display())))?;
    let mounted = mounts.is_empty() || mounts.iter().any(|m| full.starts_with(m));
    if !mounted {
        return Err(AdapterError::Refused(format!(
            "{} is outside the mounts",
            path.display()
        )));
    }
    let text = rel.to_string_lossy();
    Ok(if text.is_empty() {
        WORK.to_string()
    } else {
        format!("{WORK}/{text}")
    })
}

#[derive(Debug, Clone, Default, Serialize, Deserialize)]
struct PodSession {
    generation: u64,
    allocation_id: String,
    /// Absolute host mounts; empty is the whole storage root.
    mounts: Vec<PathBuf>,
    /// The cgroup path of each running role container.
    cgroups: BTreeMap<String, String>,
    pids: BTreeMap<String, u32>,
    stopped: bool,
    stopped_pids: Vec<u32>,
}

#[derive(Debug, Clone, Default, Serialize, Deserialize)]
struct PodJournal {
    slots: BTreeMap<String, u32>,
    sessions: BTreeMap<String, PodSession>,
}

/// The rootless Podman adapter.
pub struct PodmanAdapter {
    root: PathBuf,
    config: PodmanConfig,
    podman: Podman,
    facts: HostFacts,
    inner: ProcessAdapter,
    journal: Arc<Mutex<PodJournal>>,
}

impl std::fmt::Debug for PodmanAdapter {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("PodmanAdapter")
            .field("root", &self.root)
            .field("pool", &self.config.pool)
            .finish_non_exhaustive()
    }
}

fn lock(journal: &Mutex<PodJournal>) -> MutexGuard<'_, PodJournal> {
    journal.lock().unwrap_or_else(std::sync::PoisonError::into_inner)
}

impl PodmanAdapter {
    /// Open the adapter on `root` (the [`ProcessAdapter`] root and `podman.json`).
    ///
    /// # Errors
    ///
    /// The host cannot run role containers, or a journal cannot be read.
    pub fn open(root: impl Into<PathBuf>, config: PodmanConfig) -> Result<Self, AdapterError> {
        let root = root.into();
        let podman = Podman {
            bin: config.bin.clone(),
        };
        let info: serde_json::Value =
            serde_json::from_str(&podman.ok(&strings(&["info", "--format", "json"]))?).map_err(host_err)?;
        let facts = HostFacts::parse(&info);
        if let Some(why) = facts.refusal() {
            return Err(AdapterError::Refused(why));
        }
        let max_sessions = config.max_sessions.min(facts.slots());
        let journal: PodJournal = match std::fs::read(root.join("podman.json")) {
            Ok(bytes) => serde_json::from_slice(&bytes).map_err(host_err)?,
            Err(err) if err.kind() == std::io::ErrorKind::NotFound => PodJournal::default(),
            Err(err) => return Err(host_err(err)),
        };
        let journal = Arc::new(Mutex::new(journal));
        let shared = Arc::clone(&journal);
        let bin = config.bin.clone();
        let client_cwd = root.clone();
        let launcher: super::process::Launcher = Box::new(move |storage, session, spec| {
            let mounts = lock(&shared)
                .sessions
                .get(&session.session_id)
                .map(|s| s.mounts.clone())
                .unwrap_or_default();
            let workdir = container_path(storage, &mounts, &spec.cwd)?;
            let mut args = vec![
                "exec".to_string(),
                "--interactive".into(),
                format!("--workdir={workdir}"),
            ];
            for (name, value) in &spec.env {
                args.push(format!("--env={name}={value}"));
            }
            args.push(container_name(&session.session_id, session.generation, spec.role));
            args.extend(spec.argv.iter().cloned());
            Ok(LaunchSpec {
                program: bin.clone(),
                args,
                cwd: client_cwd.clone(),
                env: vec![("TMPDIR".into(), PODMAN_TMPDIR.into())],
                pass_env: PODMAN_ENV.to_vec(),
            })
        });
        let inner = ProcessAdapter::open(root.clone(), max_sessions)?.with_launcher(launcher);
        Ok(Self {
            root,
            config: PodmanConfig { max_sessions, ..config },
            podman,
            facts,
            inner,
            journal,
        })
    }

    /// The host facts read at open.
    #[must_use]
    pub const fn facts(&self) -> &HostFacts {
        &self.facts
    }

    /// The live spawn wait of the inner [`ProcessAdapter`].
    ///
    /// # Errors
    ///
    /// A stale session or an unknown spawn.
    pub fn wait(&self, session: &SessionHandle, spawn_id: &str, timeout: Duration) -> Result<u64, AdapterError> {
        self.inner.wait(session, spawn_id, timeout)
    }

    /// The host PID of a role container's first process (tests and the stop proof).
    ///
    /// # Errors
    ///
    /// The container cannot be inspected.
    pub fn role_pid(&self, session: &SessionHandle, role: Role) -> Result<u32, AdapterError> {
        let name = container_name(&session.session_id, session.generation, role);
        Ok(self.podman.inspect(&name)?.1)
    }

    /// Lose the adapter like a host crash: live `podman exec` clients keep running with no handle (tests).
    #[cfg(all(test, unix))]
    pub(crate) fn crash(self) {
        self.inner.crash();
    }

    fn save(&self, journal: &PodJournal) -> Result<(), AdapterError> {
        let bytes = serde_json::to_vec_pretty(journal).map_err(host_err)?;
        let temp = self.root.join("podman.json.tmp");
        // limit: podman.call (one record per allocation slot and session)
        std::fs::write(&temp, bytes).map_err(host_err)?;
        std::fs::rename(&temp, self.root.join("podman.json")).map_err(host_err)
    }

    fn unshare(&self, args: &[&str]) -> Result<(), AdapterError> {
        let mut all = vec!["unshare"];
        all.extend_from_slice(args);
        self.podman.ok(&strings(&all)).map(drop)
    }

    fn run_role(
        &self,
        handle: &SessionHandle,
        slot: Slot,
        storage: &Path,
        spec: &SessionSpec,
        role: Role,
    ) -> Result<(), AdapterError> {
        let name = container_name(&handle.session_id, handle.generation, role);
        if self.podman.exists(&name)? {
            if self.podman.inspect(&name)?.0 {
                return Ok(());
            }
            let _ = self.podman.run(&strings(&["rm", "--force", "--ignore", &name]))?;
        }
        let mut args = vec![
            "run".to_string(),
            "--detach".into(),
            format!("--name={name}"),
            format!("--label=moqui.pool={}", self.config.pool),
            format!("--label=moqui.allocation={}", handle.allocation_id),
            format!("--label=moqui.session={}", handle.session_id),
            format!("--label=moqui.generation={}", handle.generation),
            format!("--label=moqui.role={}", role_name(role)),
            "--network=none".into(),
            "--read-only".into(),
            "--cap-drop=ALL".into(),
            "--security-opt=no-new-privileges".into(),
            "--umask=0007".into(),
            format!("--user={}:{SHARED_GID}", role_uid(role)),
            format!("--workdir={WORK}"),
            format!("--pids-limit={}", spec.limits.pids.unwrap_or(DEFAULT_PIDS)),
        ];
        args.extend(slot.id_flags(role));
        if let Some(bytes) = spec.limits.memory_bytes {
            args.push(format!("--memory={bytes}"));
            args.push(format!("--memory-swap={bytes}"));
        }
        if let Some(millis) = spec.limits.cpu_millis {
            args.push(format!("--cpus={}.{:03}", millis / 1000, millis % 1000));
        }
        if spec.mounts.is_empty() {
            args.push(format!("--volume={}:{WORK}:z", storage.display()));
        } else {
            for mount in &spec.mounts {
                let target = container_path(storage, &spec.mounts, mount)?;
                args.push(format!("--volume={}:{target}:z", mount.display()));
            }
        }
        args.push(self.config.image.clone());
        args.extend(self.config.idle_argv.iter().cloned());
        self.podman.ok(&args).map(drop)
    }

    /// Remove the role containers of a session and prove them gone. Called with the journal lock held.
    fn stop_roles(&self, journal: &mut PodJournal, session_id: &str, grace: Duration) -> Result<bool, AdapterError> {
        let Some(record) = journal.sessions.get(session_id).cloned() else {
            return Ok(true);
        };
        if record.stopped {
            return Ok(true);
        }
        let mut all_gone = true;
        let mut pids = Vec::new();
        for role in ROLES {
            let name = container_name(session_id, record.generation, role);
            let cgroup = match self.podman.inspect(&name) {
                Ok((_, pid, cgroup, _)) => {
                    if pid > 0 {
                        pids.push(pid);
                    }
                    cgroup
                }
                Err(_) => record.cgroups.get(role_name(role)).cloned().unwrap_or_default(),
            };
            if !self.podman.remove(&name, &cgroup, grace)? {
                all_gone = false;
            }
        }
        if all_gone {
            if let Some(session) = journal.sessions.get_mut(session_id) {
                session.stopped = true;
                session.stopped_pids = pids;
            }
        }
        self.save(journal)?;
        Ok(all_gone)
    }

    /// The role containers of this pool: `(name, allocation, generation)`.
    fn pool_containers(&self) -> Result<Vec<(String, String, u64)>, AdapterError> {
        let out = self.podman.ok(&strings(&[
            "ps",
            "--all",
            "--filter",
            &format!("label=moqui.pool={}", self.config.pool),
            "--format",
            "json",
        ]))?;
        Ok(pool_rows(&serde_json::from_str(&out).map_err(host_err)?))
    }
}

/// `(name, allocation, generation)` of each container in `podman ps --format json` output.
#[must_use]
pub fn pool_rows(list: &serde_json::Value) -> Vec<(String, String, u64)> {
    list.as_array()
        .into_iter()
        .flatten()
        .filter_map(|row| {
            let name = row["Names"][0].as_str()?.to_string();
            let labels = &row["Labels"];
            let allocation = labels["moqui.allocation"].as_str()?.to_string();
            let generation = labels["moqui.generation"].as_str()?.parse().ok()?;
            Some((name, allocation, generation))
        })
        .collect()
}

impl ComputeAdapter for PodmanAdapter {
    fn probe(&self) -> Probe {
        let capabilities = Capabilities {
            tier: Tier::T2,
            roles_separate_uid: true,
            egress_enforced: false,
            memory_limit: true,
            cpu_limit: true,
            pid_limit: true,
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
        let used = lock(&self.journal).sessions.values().filter(|s| !s.stopped).count();
        let facts = json!({"podman": self.facts, "image": self.config.image, "network": "none"});
        Probe {
            host_kind: HostKind::Pod,
            facts_digest: facts_digest(HostKind::Pod, &capabilities, &facts),
            capabilities,
            capacity: Capacity {
                sessions_max: self.config.max_sessions,
                sessions_used: u32::try_from(used).unwrap_or(u32::MAX),
            },
            qualification_id: None,
            probed_at_ms: now_millis(),
        }
    }

    fn prepare(&self, spec: &StorageSpec) -> Result<StorageHandle, AdapterError> {
        let mut journal = lock(&self.journal);
        let slot = match journal.slots.get(&spec.allocation_id) {
            Some(slot) => *slot,
            None => {
                let used: Vec<u32> = journal.slots.values().copied().collect();
                (0..self.facts.slots())
                    .find(|s| !used.contains(s))
                    .ok_or_else(|| AdapterError::Refused("no free ID slot".into()))?
            }
        };
        let handle = self.inner.prepare(spec)?;
        if journal.slots.insert(spec.allocation_id.clone(), slot).is_none() {
            self.save(&journal)?;
        }
        let root = handle.root.display().to_string();
        self.unshare(&["chown", &format!("0:{}", Slot(slot).shared()), &root])?;
        self.unshare(&["chmod", "2770", &root])?;
        Ok(handle)
    }

    fn start(
        &self,
        session_id: &str,
        generation: u64,
        storage: &StorageHandle,
        spec: &SessionSpec,
    ) -> Result<SessionHandle, AdapterError> {
        if spec.limits.disk_bytes.is_some() {
            return Err(AdapterError::Refused("the Podman adapter has no disk quota".into()));
        }
        if spec.egress_required {
            return Err(AdapterError::Refused("the Podman adapter has no D4 egress".into()));
        }
        let mut journal = lock(&self.journal);
        let slot = journal
            .slots
            .get(&storage.allocation_id)
            .copied()
            .map(Slot)
            .ok_or_else(|| AdapterError::Unknown(storage.allocation_id.clone()))?;
        if let Some(found) = journal.sessions.get(session_id) {
            if found.generation < generation && !found.stopped {
                return Err(AdapterError::Refused(format!(
                    "generation {} of {session_id} has no stop proof",
                    found.generation
                )));
            }
        }
        let handle = self.inner.start(session_id, generation, storage, spec)?;
        let mounts = spec
            .mounts
            .iter()
            .map(|m| {
                if m.is_absolute() {
                    m.clone()
                } else {
                    storage.root.join(m)
                }
            })
            .collect::<Vec<_>>();
        let spec = SessionSpec { mounts, ..spec.clone() };
        let record = journal.sessions.entry(session_id.to_string()).or_default();
        if record.generation != generation || record.allocation_id != handle.allocation_id {
            *record = PodSession {
                generation,
                allocation_id: handle.allocation_id.clone(),
                mounts: spec.mounts.clone(),
                ..PodSession::default()
            };
        }
        self.save(&journal)?;
        for role in ROLES {
            if let Err(err) = self.run_role(&handle, slot, &storage.root, &spec, role) {
                for role in ROLES {
                    let name = container_name(session_id, generation, role);
                    let _ = self.podman.run(&strings(&["rm", "--force", "--ignore", &name]));
                }
                return Err(err);
            }
            let (_, pid, cgroup, _) = self.podman.inspect(&container_name(session_id, generation, role))?;
            if let Some(record) = journal.sessions.get_mut(session_id) {
                record.cgroups.insert(role_name(role).to_string(), cgroup);
                record.pids.insert(role_name(role).to_string(), pid);
            }
        }
        self.save(&journal)?;
        Ok(handle)
    }

    fn exec(&self, session: &SessionHandle, spec: &ExecSpec) -> Result<ExecHandle, AdapterError> {
        self.inner.exec(session, spec)
    }

    fn read(&self, session: &SessionHandle, spawn_id: &str, after: u64) -> Result<Vec<Event>, AdapterError> {
        self.inner.read(session, spawn_id, after)
    }

    fn settle(&self, session: &SessionHandle, spawn_id: &str) -> Result<(), AdapterError> {
        self.inner.settle(session, spawn_id)
    }

    fn stats(&self, session: &SessionHandle) -> Result<Stats, AdapterError> {
        let mut stats = self.inner.stats(session)?;
        stats.rss_bytes = 0;
        for role in ROLES {
            let name = container_name(&session.session_id, session.generation, role);
            if let Ok((_, _, cgroup, oom)) = self.podman.inspect(&name) {
                stats.rss_bytes += read_u64(&cgroup_dir(&cgroup).join("memory.current"));
                stats.oom_events += oom_kills(&cgroup).max(u32::from(oom));
            }
        }
        Ok(stats)
    }

    fn stop(&self, session: &SessionHandle, grace: Duration) -> Result<StopOutcome, AdapterError> {
        let mut journal = lock(&self.journal);
        let record = journal
            .sessions
            .get(&session.session_id)
            .filter(|s| s.generation == session.generation && s.allocation_id == session.allocation_id)
            .cloned();
        if record.is_none() {
            // the inner adapter gives the stale or unknown answer
            return self.inner.stop(session, grace);
        }
        if !self.stop_roles(&mut journal, &session.session_id, grace)? {
            return Ok(StopOutcome::Unconfirmed(format!(
                "a role container of {} generation {} is still present",
                session.session_id, session.generation
            )));
        }
        match self.inner.stop(session, grace)? {
            StopOutcome::Proven(_) => {}
            unconfirmed @ StopOutcome::Unconfirmed(_) => return Ok(unconfirmed),
        }
        let pids = journal
            .sessions
            .get(&session.session_id)
            .map(|s| s.stopped_pids.clone())
            .unwrap_or_default();
        Ok(StopOutcome::Proven(StopProof {
            session_id: session.session_id.clone(),
            generation: session.generation,
            allocation_id: session.allocation_id.clone(),
            method: "oci-removed",
            pids,
        }))
    }

    fn collect(&self, recorded: &[Recorded]) -> Vec<Collected> {
        let grace = Duration::from_secs(2);
        let mut journal = lock(&self.journal);
        let mut held: Vec<String> = Vec::new();
        let live = |allocation: &str, generation: u64| {
            recorded
                .iter()
                .any(|r| r.allocation_id == allocation && r.generation == Some(generation))
        };
        // sessions in the journal that are not the recorded live generation
        let fenced: Vec<(String, String)> = journal
            .sessions
            .iter()
            .filter(|(_, s)| !s.stopped && !live(&s.allocation_id, s.generation))
            .map(|(id, s)| (id.clone(), s.allocation_id.clone()))
            .collect();
        for (session_id, allocation) in fenced {
            if !matches!(self.stop_roles(&mut journal, &session_id, grace), Ok(true)) {
                held.push(allocation);
            }
        }
        // containers of the pool with no journal record (a crash between run and the journal write)
        match self.pool_containers() {
            Ok(containers) => {
                for (name, allocation, generation) in containers {
                    if live(&allocation, generation) {
                        continue;
                    }
                    if !matches!(self.podman.remove(&name, "", grace), Ok(true)) {
                        held.push(allocation);
                    }
                }
            }
            Err(err) => {
                tracing::warn!("agent code: podman containers were not listed: {err}");
                held.extend(journal.slots.keys().cloned());
            }
        }
        held.sort();
        held.dedup();
        // storage of an allocation that will be removed: the roles own its files
        for allocation in journal.slots.keys() {
            let removed = !recorded.iter().any(|r| &r.allocation_id == allocation) && !held.contains(allocation);
            if removed {
                let root = self.root.join("storage").join(allocation);
                if root.exists() {
                    let path = root.display().to_string();
                    if self.unshare(&["rm", "-rf", "--", &path]).is_err() {
                        held.push(allocation.clone());
                    }
                }
            }
        }
        // a held allocation stays in the inner journal: pass it as recorded with its live generation
        let mut keep: Vec<Recorded> = recorded.to_vec();
        for allocation in &held {
            if !keep.iter().any(|r| &r.allocation_id == allocation) {
                keep.push(Recorded {
                    allocation_id: allocation.clone(),
                    generation: None,
                });
            }
        }
        let mut out: Vec<Collected> = self
            .inner
            .collect(&keep)
            .into_iter()
            .filter(|c| !matches!(c, Collected::Absent(id) if held.contains(id)))
            .collect();
        for allocation in &held {
            out.retain(|c| !matches!(c, Collected::Quarantined(id) if id == allocation));
            out.push(Collected::Quarantined(allocation.clone()));
        }
        for collected in &out {
            if let Collected::Removed(allocation) = collected {
                journal.slots.remove(allocation);
                journal.sessions.retain(|_, s| &s.allocation_id != allocation);
            }
        }
        if let Err(err) = self.save(&journal) {
            tracing::warn!("agent code: the podman journal was not written after collect: {err}");
        }
        out
    }
}
