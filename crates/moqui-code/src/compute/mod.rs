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

//! The compute adapter contract (plans/agent-code/15-Environments.md §1, D12, D13). Every place that runs agent work
//! is one [`ComputeAdapter`]. The kernel, the drivers, the event log and the clients do not change between adapters.
//!
//! | Operation | Replay rule |
//! |---|---|
//! | [`ComputeAdapter::probe`] | Read only. |
//! | [`ComputeAdapter::prepare`] | The same allocation ID and inputs give the same handle. Changed inputs are refused. |
//! | [`ComputeAdapter::start`] | The same session ID and generation give the same handle. Changed inputs or an older generation are refused. A newer generation needs the old one stopped. |
//! | [`ComputeAdapter::exec`] | The same spawn ID and input digest give the same handle. Another digest is refused. An uncertain spawn must be settled first. |
//! | [`ComputeAdapter::read`] | Reattach: events after a cursor. A stale generation or a cursor past the committed end is refused. |
//! | [`ComputeAdapter::stop`] | Only the exact session and generation. The answer is a proof or "unconfirmed". |
//! | [`ComputeAdapter::collect`] | Reconcile by allocation ID and generation. Fence first; keep storage while a stop is unconfirmed. |
//!
//! [`place`] checks a probe against what the work needs before dispatch. Phase E0 has one adapter:
//! [`process::ProcessAdapter`], the `PoC` process host. It reports tier `T0`, so [`place`] never admits it for
//! live work; it runs the fixtures and `EN-CONF`.

pub mod kube;
pub mod podman;
pub mod process;

#[cfg(all(test, unix))]
mod podman_tests;
#[cfg(test)]
mod tests;

use std::path::PathBuf;
use std::time::Duration;

use moqui_core::entity::EntityFacade;
use moqui_lib::error::Error;
use moqui_lib::object::Value;
use serde::{Deserialize, Serialize};
use serde_json::json;

use crate::support::{now_millis, stamp, text_of};

/// The pool entity (plan 15 §1.2).
pub const POOL: &str = "moqui.agent.code.AgentComputePool";

/// A probe older than this is stale: placement refuses it (plan 15 §3).
pub const PROBE_MAX_AGE: Duration = Duration::from_secs(15 * 60);

/// The isolation tier (plan 15 §3). `T0` is no sandbox: fixtures only, never placed.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash, Serialize, Deserialize)]
pub enum Tier {
    T0,
    T1,
    T2,
    T3,
    T4,
}

impl Tier {
    #[must_use]
    pub const fn enum_id(self) -> &'static str {
        match self {
            Self::T0 => "AgtiT0",
            Self::T1 => "AgtiT1",
            Self::T2 => "AgtiT2",
            Self::T3 => "AgtiT3",
            Self::T4 => "AgtiT4",
        }
    }

    /// The lowest tier for a project with no policy row: `T4` for shared or untrusted work, `T1` for a person's own
    /// trusted desktop work (plan 15 §1.2 `compute.minTier`).
    #[must_use]
    pub const fn default_min(shared: bool) -> Self {
        if shared {
            Self::T4
        } else {
            Self::T1
        }
    }
}

/// The adapter kind, the `AgentHostKind` enumeration.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
pub enum HostKind {
    Local,
    Ssh,
    Kube,
    Pod,
    Vm,
    KubeSandbox,
    Api,
}

impl HostKind {
    #[must_use]
    pub const fn enum_id(self) -> &'static str {
        match self {
            Self::Local => "AgwhLocal",
            Self::Ssh => "AgwhSsh",
            Self::Kube => "AgwhKube",
            Self::Pod => "AgwhPod",
            Self::Vm => "AgwhVm",
            Self::KubeSandbox => "AgwhKubeSandbox",
            Self::Api => "AgwhApi",
        }
    }
}

/// What an adapter can enforce (the capability list of plan 15 §1).
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Capabilities {
    pub tier: Tier,
    pub roles_separate_uid: bool,
    pub egress_enforced: bool,
    pub memory_limit: bool,
    pub cpu_limit: bool,
    pub pid_limit: bool,
    pub disk_quota: bool,
    pub snapshot: bool,
    pub fork: bool,
    pub gpu: bool,
    pub kvm: bool,
    pub devices_android: bool,
    pub devices_ios: bool,
    pub arch: String,
    pub os: String,
}

/// Sessions the adapter can hold, and holds now.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub struct Capacity {
    pub sessions_max: u32,
    pub sessions_used: u32,
}

/// The answer of [`ComputeAdapter::probe`].
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Probe {
    pub host_kind: HostKind,
    pub capabilities: Capabilities,
    pub capacity: Capacity,
    /// The qualification that admitted these facts; `None` for an adapter with no passed `EN-TIER`.
    pub qualification_id: Option<String>,
    /// SHA-256 of the capabilities and host facts. A change withdraws the pool.
    pub facts_digest: String,
    pub probed_at_ms: i64,
}

/// The digest of the facts that qualification depends on.
#[must_use]
pub fn facts_digest(host_kind: HostKind, capabilities: &Capabilities, facts: &serde_json::Value) -> String {
    crate::command::command_hash(&json!({
        "hostKind": host_kind.enum_id(),
        "capabilities": serde_json::to_value(capabilities).unwrap_or_default(),
        "facts": facts,
    }))
}

/// The three roles of D3.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
pub enum Role {
    /// Trusted: the supervisor side.
    Runner,
    /// Untrusted: runs the harness CLI.
    Agent,
    /// Untrusted: runs each task command sent through `code-exec`.
    Work,
}

/// Hard limits a session asks for. A limit the adapter cannot enforce refuses the start (plan 15 §1.1).
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct Limits {
    pub memory_bytes: Option<u64>,
    pub cpu_millis: Option<u32>,
    pub pids: Option<u32>,
    pub disk_bytes: Option<u64>,
}

/// The input of [`ComputeAdapter::prepare`].
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct StorageSpec {
    pub work_root_id: String,
    pub allocation_id: String,
    /// Pinned image references (digests).
    pub image_refs: Vec<String>,
}

/// Prepared storage for one allocation.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct StorageHandle {
    pub allocation_id: String,
    /// The approved workspace. Nothing outside it is mounted.
    pub root: PathBuf,
}

/// The session spec: the same on every adapter (plan 15 §1.1).
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct SessionSpec {
    /// Paths the roles may reach. Each must be inside the storage root.
    pub mounts: Vec<PathBuf>,
    pub limits: Limits,
    /// Names of host variables a spawn may get; nothing else passes.
    pub env_allow: Vec<String>,
    /// The session must have D4 egress.
    pub egress_required: bool,
}

/// A started session. Every later call names the exact session and generation.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct SessionHandle {
    pub session_id: String,
    pub generation: u64,
    pub allocation_id: String,
}

/// The input of [`ComputeAdapter::exec`].
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct ExecSpec {
    pub attempt: u32,
    pub spawn_id: String,
    pub role: Role,
    pub argv: Vec<String>,
    pub env: Vec<(String, String)>,
    pub cwd: PathBuf,
}

impl ExecSpec {
    /// The digest that a replay of this spawn must match.
    #[must_use]
    pub fn digest(&self) -> String {
        crate::command::command_hash(&serde_json::to_value(self).unwrap_or_default())
    }
}

/// A started spawn.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ExecHandle {
    pub spawn_id: String,
    /// The committed event cursor when the handle was given.
    pub cursor: u64,
}

/// One spawn event. `seq` starts at 1.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Event {
    pub seq: u64,
    pub kind: EventKind,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub enum EventKind {
    Stdout(String),
    /// A stdout line over the line limit, dropped.
    TooLong,
    /// The event log reached its byte limit: later output is dropped. The exit is still recorded.
    Truncated,
    /// The process ended; `None` when a signal ended it.
    Exit(Option<i32>),
    /// The adapter lost the process (a host restart) and settled it: the outcome is not known.
    Lost,
}

/// The outcome of [`ComputeAdapter::stop`].
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum StopOutcome {
    Proven(StopProof),
    /// The adapter cannot prove the stop. Hold capacity and storage; revoke write access.
    Unconfirmed(String),
}

/// A termination proof for the exact allocation and generation (plan 15 §1, the stop proof table).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct StopProof {
    pub session_id: String,
    pub generation: u64,
    pub allocation_id: String,
    /// What was checked, for example `process-exit`.
    pub method: &'static str,
    /// The processes that were proven gone.
    pub pids: Vec<u32>,
}

/// Role usage from [`ComputeAdapter::stats`].
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct Stats {
    pub running: u32,
    pub rss_bytes: u64,
    pub oom_events: u32,
}

/// An allocation the server has a record of, for [`ComputeAdapter::collect`].
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Recorded {
    pub allocation_id: String,
    /// The live session generation; `None` when the allocation should have no session.
    pub generation: Option<u64>,
}

/// One result of [`ComputeAdapter::collect`].
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Collected {
    /// Not in the records: its sessions were stopped with proof and its storage removed.
    Removed(String),
    /// A stop is unconfirmed: storage and capacity stay quarantined.
    Quarantined(String),
    /// Recorded but absent on the adapter.
    Absent(String),
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum AdapterError {
    /// Policy or the adapter refuses the request.
    Refused(String),
    /// The ID is known with other inputs.
    Changed(String),
    /// The generation is older than the adapter's record.
    Stale {
        have: u64,
        got: u64,
    },
    /// A spawn of the session is uncertain; settle it first.
    Unsettled(String),
    Unknown(String),
    Unsupported(&'static str),
    Host(String),
}

impl std::fmt::Display for AdapterError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            Self::Refused(why) => write!(f, "refused: {why}"),
            Self::Changed(id) => write!(f, "{id} is known with other inputs"),
            Self::Stale { have, got } => write!(f, "generation {got} is older than {have}"),
            Self::Unsettled(spawn) => write!(f, "spawn {spawn} is uncertain; settle it first"),
            Self::Unknown(id) => write!(f, "{id} is not known"),
            Self::Unsupported(op) => write!(f, "this adapter has no {op}"),
            Self::Host(why) => write!(f, "host: {why}"),
        }
    }
}

impl std::error::Error for AdapterError {}

/// The contract every place that runs agent work implements (plan 15 §1).
pub trait ComputeAdapter: Send + Sync {
    /// Capabilities, tier, capacity and qualification. Read only.
    fn probe(&self) -> Probe;

    /// # Errors
    ///
    /// [`AdapterError::Changed`] for a known allocation ID with other inputs.
    fn prepare(&self, spec: &StorageSpec) -> Result<StorageHandle, AdapterError>;

    /// # Errors
    ///
    /// Changed inputs, a stale generation, a live older generation, a mount outside the storage or a limit the
    /// adapter cannot enforce.
    fn start(
        &self,
        session_id: &str,
        generation: u64,
        storage: &StorageHandle,
        spec: &SessionSpec,
    ) -> Result<SessionHandle, AdapterError>;

    /// # Errors
    ///
    /// A stale session, a changed spawn digest, an unsettled spawn or a cwd outside the storage.
    fn exec(&self, session: &SessionHandle, spec: &ExecSpec) -> Result<ExecHandle, AdapterError>;

    /// Events of `spawn_id` after `after` (reattach).
    ///
    /// # Errors
    ///
    /// A stale session or a cursor past the committed end.
    fn read(&self, session: &SessionHandle, spawn_id: &str, after: u64) -> Result<Vec<Event>, AdapterError>;

    /// End an uncertain spawn and record [`EventKind::Lost`].
    ///
    /// # Errors
    ///
    /// When the spawn is not known or cannot be stopped.
    fn settle(&self, session: &SessionHandle, spawn_id: &str) -> Result<(), AdapterError>;

    /// # Errors
    ///
    /// A stale or unknown session.
    fn stats(&self, session: &SessionHandle) -> Result<Stats, AdapterError>;

    /// # Errors
    ///
    /// A stale or unknown session. A stop that cannot be proven is [`StopOutcome::Unconfirmed`], not an error.
    fn stop(&self, session: &SessionHandle, grace: Duration) -> Result<StopOutcome, AdapterError>;

    /// Reconcile with the server's records: fence and remove what is not recorded.
    fn collect(&self, recorded: &[Recorded]) -> Vec<Collected>;

    /// # Errors
    ///
    /// [`AdapterError::Unsupported`] when the adapter has no terminals.
    fn attach_pty(&self, _session: &SessionHandle, _terminal_id: &str) -> Result<(), AdapterError> {
        Err(AdapterError::Unsupported("attach_pty"))
    }

    /// # Errors
    ///
    /// [`AdapterError::Unsupported`] when the adapter has no preview relay.
    fn ports(&self, _session: &SessionHandle) -> Result<Vec<String>, AdapterError> {
        Err(AdapterError::Unsupported("ports"))
    }

    /// # Errors
    ///
    /// [`AdapterError::Unsupported`] when the adapter has no snapshots.
    fn snapshot(&self, _storage: &StorageHandle, _proof: &StopProof) -> Result<String, AdapterError> {
        Err(AdapterError::Unsupported("snapshot"))
    }

    /// # Errors
    ///
    /// [`AdapterError::Unsupported`] until the work root bundle (plan 15 §5.3, phase E2).
    fn export_bundle(&self, _storage: &StorageHandle) -> Result<PathBuf, AdapterError> {
        Err(AdapterError::Unsupported("export_bundle"))
    }

    /// # Errors
    ///
    /// [`AdapterError::Unsupported`] until the work root bundle (plan 15 §5.3, phase E2).
    fn import_bundle(&self, _bundle: &std::path::Path) -> Result<StorageHandle, AdapterError> {
        Err(AdapterError::Unsupported("import_bundle"))
    }
}

/// What the work needs from a pool.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Need {
    pub min_tier: Tier,
    pub limits: Limits,
    pub egress_required: bool,
    /// The digest recorded at qualification; a probe with other facts is refused.
    pub qualified_digest: Option<String>,
}

/// Why [`place`] refused a pool.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Refusal {
    /// `T0` is never placed (the `compute.allowT0` setting is removed).
    NoSandbox,
    BelowTier {
        need: Tier,
        have: Tier,
    },
    Unqualified,
    StaleProbe,
    FactsChanged,
    Missing(&'static str),
    Full,
}

impl std::fmt::Display for Refusal {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            Self::NoSandbox => f.write_str("the adapter has no sandbox (T0)"),
            Self::BelowTier { need, have } => write!(f, "the project needs {need:?}; the adapter gives {have:?}"),
            Self::Unqualified => f.write_str("the adapter has no qualification"),
            Self::StaleProbe => f.write_str("the probe is stale"),
            Self::FactsChanged => f.write_str("the host facts changed since qualification"),
            Self::Missing(control) => write!(f, "the adapter cannot enforce {control}"),
            Self::Full => f.write_str("the pool is full"),
        }
    }
}

/// Check `probe` against `need` before dispatch (D13). The effective tier is the probe's tier.
///
/// # Errors
///
/// The first [`Refusal`] in the order of the checks.
pub fn place(probe: &Probe, need: &Need, now_ms: i64) -> Result<Tier, Refusal> {
    let caps = &probe.capabilities;
    if caps.tier == Tier::T0 {
        return Err(Refusal::NoSandbox);
    }
    if caps.tier < need.min_tier {
        return Err(Refusal::BelowTier {
            need: need.min_tier,
            have: caps.tier,
        });
    }
    if probe.qualification_id.is_none() {
        return Err(Refusal::Unqualified);
    }
    let max_age = i64::try_from(PROBE_MAX_AGE.as_millis()).unwrap_or(i64::MAX);
    if now_ms.saturating_sub(probe.probed_at_ms) > max_age || probe.probed_at_ms > now_ms {
        return Err(Refusal::StaleProbe);
    }
    if need.qualified_digest.as_deref() != Some(probe.facts_digest.as_str()) {
        return Err(Refusal::FactsChanged);
    }
    let limits = &need.limits;
    let missing = [
        (limits.memory_bytes.is_some() && !caps.memory_limit, "memory_limit"),
        (limits.cpu_millis.is_some() && !caps.cpu_limit, "cpu_limit"),
        (limits.pids.is_some() && !caps.pid_limit, "pid_limit"),
        (limits.disk_bytes.is_some() && !caps.disk_quota, "disk_quota"),
        (need.egress_required && !caps.egress_enforced, "egress_enforced"),
    ];
    if let Some((_, control)) = missing.into_iter().find(|(gap, _)| *gap) {
        return Err(Refusal::Missing(control));
    }
    if probe.capacity.sessions_used >= probe.capacity.sessions_max {
        return Err(Refusal::Full);
    }
    Ok(caps.tier)
}

/// The state written by [`record_probe`].
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum PoolState {
    Ready,
    /// The facts changed after qualification: capacity is withdrawn until it qualifies again.
    Withdrawn,
}

impl PoolState {
    #[must_use]
    pub const fn name(self) -> &'static str {
        match self {
            Self::Ready => "ready",
            Self::Withdrawn => "withdrawn",
        }
    }
}

/// Write the probe to the `AgentComputePool` row. A qualified pool whose facts digest changed is withdrawn (plan 15
/// §1: compare live facts at start and after reconnect). A withdrawn pool stays withdrawn until a new qualification
/// ID is written.
///
/// # Errors
///
/// When the row cannot be read or written.
pub fn record_probe(facade: &EntityFacade, pool_id: &str, machine_id: &str, probe: &Probe) -> Result<PoolState, Error> {
    let old = facade
        .find(POOL)?
        .eq("poolId", Value::string(pool_id))
        .disable_authz()
        .one()?;
    let state = match &old {
        Some(row) => {
            let same_qualification = text_of(row, "qualificationId") == probe.qualification_id;
            let was_withdrawn = text_of(row, "state").as_deref() == Some(PoolState::Withdrawn.name());
            let changed = text_of(row, "factsDigest").as_deref() != Some(probe.facts_digest.as_str());
            if same_qualification && probe.qualification_id.is_some() && (was_withdrawn || changed) {
                PoolState::Withdrawn
            } else {
                PoolState::Ready
            }
        }
        None => PoolState::Ready,
    };
    let mut row = facade.make_value(POOL)?;
    row.set("poolId", Value::string(pool_id));
    row.set("hostKindEnumId", Value::string(probe.host_kind.enum_id()));
    row.set("machineId", Value::string(machine_id));
    row.set("tierEnumId", Value::string(probe.capabilities.tier.enum_id()));
    row.set(
        "capabilitiesJson",
        Value::string(serde_json::to_string(&probe.capabilities).unwrap_or_default()),
    );
    row.set(
        "capacityJson",
        Value::string(serde_json::to_string(&probe.capacity).unwrap_or_default()),
    );
    row.set("state", Value::string(state.name()));
    row.set("lastProbeAt", stamp(probe.probed_at_ms.min(now_millis())));
    match &probe.qualification_id {
        Some(id) => row.set("qualificationId", Value::string(id)),
        None => row.set("qualificationId", Value::Null),
    }
    // a withdrawn pool keeps the digest it was qualified with, so the next probe is compared against that one
    let digest = match (&old, state) {
        (Some(old), PoolState::Withdrawn) => text_of(old, "factsDigest").unwrap_or_default(),
        _ => probe.facts_digest.clone(),
    };
    row.set("factsDigest", Value::string(digest));
    row.create_or_update(facade)?;
    Ok(state)
}
