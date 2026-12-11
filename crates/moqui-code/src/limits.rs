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

//! The resource limit catalog and its admission ledger (Agent Code plan 34 §1 and §7, D74).
//!
//! | Rule | Here |
//! |---|---|
//! | Each code path that uses a resource is a registered [`EntryPoint`] | [`ENTRY_POINTS`]; `scripts/check-limits.py` fails CI for an unmarked resource call |
//! | Each entry point dimension has a finite `ResourceLimit` row | Seed rows in `data/AgentCodeLimitData.xml`; [`Catalog::faults`] at startup |
//! | No row, no use. Zero is a hard zero | [`Ledger::reserve`] refuses with [`Refusal::NoLimit`] or [`Refusal::Full`] |
//! | Every enclosing scope counts | A reservation charges each matching row of the scope chain, all or none |
//! | Rate windows are not concurrency slots | A row with `window_ms > 0` counts uses in its window; a release does not return them |
//! | A retry reuses its booking | The same effect key gives the same booking and no new charge |
//! | Settlement reserves stay held | A booking's settle part is held after [`Ledger::release`] until its enforcer calls [`Ledger::settle`] |
//! | An agent cannot raise a limit | [`Catalog::change`] refuses an agent; an increase needs a person allowed to raise; each change is audited |
//! | A decrease applies to new admissions | Held use over the new bound is listed by [`Ledger::over_bound`] to drain |

use std::collections::{BTreeMap, BTreeSet, HashMap};
use std::fmt;
use std::sync::{Mutex, MutexGuard, PoisonError};

/// The seed catalog: one row for each dimension of each entry point, at the cell scope.
pub const SEED: &str = include_str!("../../../runtime/components/base/agent-code/data/AgentCodeLimitData.xml");

/// The catalog entity.
pub const ENTITY: &str = "moqui.agent.code.ResourceLimit";

/// The scope type every reservation chain starts with. Its rows are the deployment's ceilings.
pub const CELL: &str = "cell";

/// A scope id that matches every scope of its type when no row names the exact id.
pub const ANY: &str = "*";

/// One code path that uses a resource, with the dimensions it charges and the component that enforces them.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct EntryPoint {
    pub id: &'static str,
    pub resource: &'static str,
    pub dimensions: &'static [&'static str],
    /// The `enforcementId` the catalog rows of this entry point must name.
    pub enforcer: &'static str,
}

/// A harness process and its stdout and stderr threads ([`crate::host::ProcessHost::spawn`]).
pub const HOST_SPAWN: EntryPoint = EntryPoint {
    id: "host.spawn",
    resource: "compute",
    dimensions: &["sessions"],
    enforcer: "host.ProcessHost",
};

/// The bytes a harness process may write: one stdout line and its stderr log.
pub const HOST_OUTPUT: EntryPoint = EntryPoint {
    id: "host.output",
    resource: "execution",
    dimensions: &["line-bytes", "log-bytes"],
    enforcer: "host.ProcessHost",
};

/// A `git` process for a checkpoint ([`crate::checkpoint`]).
pub const CHECKPOINT_GIT: EntryPoint = EntryPoint {
    id: "checkpoint.git",
    resource: "execution",
    dimensions: &["git-processes"],
    enforcer: "checkpoint.git",
};

/// The environment id file ([`crate::environment`]).
pub const ENVIRONMENT_ID: EntryPoint = EntryPoint {
    id: "environment.id",
    resource: "storage",
    dimensions: &["id-file-bytes"],
    enforcer: "environment.id_file",
};

/// One broker operation that runs a command ([`crate::egress::Broker::call`]).
pub const BROKER_CALL: EntryPoint = EntryPoint {
    id: "broker.call",
    resource: "broker",
    dimensions: &["in-flight", "calls"],
    enforcer: "limits.Ledger",
};

/// Every registered entry point. A resource call in this crate names one of these ids in a `limit:` comment.
/// The journal and event log of the process compute adapter ([`crate::compute::process`]). The journal is bounded by
/// the sessions of [`HOST_SPAWN`]; each spawn's event log by `event-bytes`.
pub const COMPUTE_JOURNAL: EntryPoint = EntryPoint {
    id: "compute.journal",
    resource: "execution",
    dimensions: &["event-bytes"],
    enforcer: "compute.ProcessAdapter",
};

/// One task command in the `work` container through `code-exec` ([`crate::exec`]): concurrent spawns per pod and the
/// output bytes of one spawn.
pub const EXEC_SPAWN: EntryPoint = EntryPoint {
    id: "exec.spawn",
    resource: "execution",
    dimensions: &["spawns", "spawn-output-bytes"],
    enforcer: "exec.CodeExec",
};

/// One kubectl call for a session Pod ([`crate::kube`]): its stdout and stderr bytes.
pub const KUBE_CALL: EntryPoint = EntryPoint {
    id: "kube.call",
    resource: "kube",
    dimensions: &["kubectl-output-bytes"],
    enforcer: "kube.Kubectl",
};

/// One D77 intake or output scan ([`crate::egress::intake`]): reserved bytes, nesting depth and time.
pub const INTAKE_SCAN: EntryPoint = EntryPoint {
    id: "intake.scan",
    resource: "intake",
    dimensions: &["scan-bytes", "scan-depth", "scan-millis"],
    enforcer: "egress.Intake",
};

/// The lab-note index worker ([`crate::labnotes`]): files per root, bytes per note, reply bytes.
pub const LABNOTES_INDEX: EntryPoint = EntryPoint {
    id: "labnotes.index",
    resource: "labnotes",
    dimensions: &["index-files", "note-bytes", "reply-bytes"],
    enforcer: "labnotes.Index",
};

/// The reflink workspace clone ([`crate::reflink`]): the largest booking in bytes and inodes.
pub const WORKSPACE_CLONE: EntryPoint = EntryPoint {
    id: "workspace.clone",
    resource: "workspace",
    dimensions: &["clone-bytes", "clone-inodes"],
    enforcer: "reflink.Clone",
};

/// One `podman` call of the Podman adapter ([`crate::compute::podman`]): output bytes, and the PID limit of a role
/// container when the session asks for none.
pub const PODMAN_CALL: EntryPoint = EntryPoint {
    id: "podman.call",
    resource: "compute",
    dimensions: &["podman-output-bytes", "role-pids"],
    enforcer: "compute.PodmanAdapter",
};

/// The `moqui-egress` and lab control-plane HTTP listeners ([`crate::egress::server`]): concurrent sockets and max
/// HTTP request bytes.
pub const EGRESS_SERVER: EntryPoint = EntryPoint {
    id: "egress.server",
    resource: "broker",
    dimensions: &["connections", "request-bytes"],
    enforcer: "egress.Server",
};

pub const ENTRY_POINTS: &[EntryPoint] = &[
    HOST_SPAWN,
    HOST_OUTPUT,
    CHECKPOINT_GIT,
    ENVIRONMENT_ID,
    BROKER_CALL,
    COMPUTE_JOURNAL,
    EXEC_SPAWN,
    KUBE_CALL,
    INTAKE_SCAN,
    LABNOTES_INDEX,
    WORKSPACE_CLONE,
    PODMAN_CALL,
    EGRESS_SERVER,
];

/// The enforcers that exist. A row that names another one disables its entry point.
pub const ENFORCERS: &[&str] = &[
    "host.ProcessHost",
    "exec.CodeExec",
    "kube.Kubectl",
    "egress.Intake",
    "egress.Server",
    "labnotes.Index",
    "reflink.Clone",
    "compute.PodmanAdapter",
    "compute.ProcessAdapter",
    "checkpoint.git",
    "environment.id_file",
    "limits.Ledger",
    "kubernetes.ResourceQuota",
    "kubernetes.LimitRange",
];

/// The owner roles of the D80 manifest (plan 21b).
pub const OWNERS: &[&str] = &[
    "Platform",
    "Agent runtime",
    "Security",
    "Agent Code server",
    "Git",
    "Reliability",
    "Infrastructure",
    "Environment",
    "Clients",
    "Durable engine",
    "Devices",
    "SRE",
    "Platform data",
    "Front-end",
];

/// The key of one `ResourceLimit` row.
#[derive(Clone, Debug, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub struct LimitKey {
    pub resource: String,
    pub scope_type: String,
    pub scope_id: String,
    pub dimension: String,
}

impl LimitKey {
    #[must_use]
    pub fn new(resource: &str, scope_type: &str, scope_id: &str, dimension: &str) -> Self {
        Self {
            resource: resource.into(),
            scope_type: scope_type.into(),
            scope_id: scope_id.into(),
            dimension: dimension.into(),
        }
    }
}

impl fmt::Display for LimitKey {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(
            f,
            "{}/{}:{}/{}",
            self.resource, self.scope_type, self.scope_id, self.dimension
        )
    }
}

/// One `ResourceLimit` row.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct LimitRow {
    pub key: LimitKey,
    pub revision: u64,
    pub setting_key: String,
    pub unit: String,
    /// Zero for a concurrency bound; else the rate window in milliseconds.
    pub window_ms: i64,
    pub owner: String,
    pub enforcement_id: String,
    pub value: u64,
}

/// Reads the rows of a catalog data file: one `ResourceLimit` element on each line.
///
/// # Errors
/// A line with a missing or bad attribute.
pub fn parse_rows(text: &str) -> Result<Vec<LimitRow>, String> {
    let mut rows = Vec::new();
    for (n, line) in text.lines().enumerate() {
        let line = line.trim();
        if !line.starts_with("<moqui.agent.code.ResourceLimit ") {
            continue;
        }
        let attr = |name: &str| -> Result<String, String> {
            let open = format!(" {name}=\"");
            let start = line.find(&open).ok_or(format!("line {}: no {name}", n + 1))? + open.len();
            let len = line[start..].find('"').ok_or(format!("line {}: open {name}", n + 1))?;
            Ok(line[start..start + len].to_string())
        };
        let number = |name: &str| -> Result<u64, String> {
            attr(name)?
                .parse()
                .map_err(|_| format!("line {}: {name} is not a whole number", n + 1))
        };
        rows.push(LimitRow {
            key: LimitKey::new(
                &attr("resourceType")?,
                &attr("scopeType")?,
                &attr("scopeId")?,
                &attr("dimension")?,
            ),
            revision: number("revision")?,
            setting_key: attr("settingKey")?,
            unit: attr("unit")?,
            window_ms: i64::try_from(number("windowMs")?).map_err(|_| format!("line {}: windowMs", n + 1))?,
            owner: attr("ownerRole")?,
            enforcement_id: attr("enforcementId")?,
            value: number("limitValue")?,
        });
    }
    Ok(rows)
}

/// Who asks for a catalog change.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Actor {
    /// An agent run. It can never change the catalog.
    Agent { run_id: String },
    /// A person. `may_raise` is the permission to raise a limit; any person may lower one.
    Person { user_id: String, may_raise: bool },
}

/// Why a catalog change was refused.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum ChangeError {
    AgentRefused,
    NotAllowedToRaise,
    NoReason,
}

impl fmt::Display for ChangeError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::AgentRefused => f.write_str("an agent cannot change a resource limit"),
            Self::NotAllowedToRaise => f.write_str("only an authorized person can raise a resource limit"),
            Self::NoReason => f.write_str("a limit change needs a reason"),
        }
    }
}

impl std::error::Error for ChangeError {}

/// The `ResourceLimit` rows in force, with the audit of their changes.
#[derive(Clone, Debug, Default)]
pub struct Catalog {
    rows: BTreeMap<LimitKey, LimitRow>,
    audit: Vec<String>,
}

impl Catalog {
    /// A catalog of `rows`.
    ///
    /// # Errors
    /// Two rows with the same key.
    pub fn new(rows: Vec<LimitRow>) -> Result<Self, String> {
        let mut map = BTreeMap::new();
        for row in rows {
            let key = row.key.clone();
            if map.insert(key.clone(), row).is_some() {
                return Err(format!("{key} is in the catalog twice"));
            }
        }
        Ok(Self {
            rows: map,
            audit: Vec::new(),
        })
    }

    /// The catalog in the `ResourceLimit` entity.
    ///
    /// # Errors
    /// The find failed, or a row has an empty key field or a bad number.
    pub fn load(facade: &moqui_core::entity::EntityFacade) -> Result<Self, String> {
        use crate::support::{int_of, text_of};
        let list = facade
            .find(ENTITY)
            .and_then(|find| find.disable_authz().list())
            .map_err(|err| format!("{ENTITY}: {err}"))?;
        let mut rows = Vec::new();
        for value in list.iter() {
            let text = |name: &str| text_of(value, name).unwrap_or_default();
            let whole = |name: &str| -> Result<u64, String> {
                int_of(value, name)
                    .and_then(|n| u64::try_from(n).ok())
                    .ok_or_else(|| format!("{ENTITY} {name} is not a whole number"))
            };
            let key = LimitKey::new(
                &text("resourceType"),
                &text("scopeType"),
                &text("scopeId"),
                &text("dimension"),
            );
            if key.resource.is_empty()
                || key.scope_type.is_empty()
                || key.scope_id.is_empty()
                || key.dimension.is_empty()
            {
                return Err(format!("{ENTITY} has a row with an empty key field"));
            }
            rows.push(LimitRow {
                key,
                revision: whole("revision")?,
                setting_key: text("settingKey"),
                unit: text("unit"),
                window_ms: i64::try_from(whole("windowMs")?).map_err(|_| format!("{ENTITY} windowMs"))?,
                owner: text("ownerRole"),
                enforcement_id: text("enforcementId"),
                value: whole("limitValue")?,
            });
        }
        Self::new(rows)
    }

    /// The seed catalog ([`SEED`]).
    ///
    /// # Errors
    /// The seed file does not parse.
    pub fn seed() -> Result<Self, String> {
        Self::new(parse_rows(SEED)?)
    }

    #[must_use]
    pub fn row(&self, key: &LimitKey) -> Option<&LimitRow> {
        self.rows.get(key)
    }

    /// The cell value of `dimension` for `entry`: the effective setting its enforcer must apply.
    #[must_use]
    pub fn cell_value(&self, entry: &EntryPoint, dimension: &str) -> Option<u64> {
        self.rows
            .get(&LimitKey::new(entry.resource, CELL, ANY, dimension))
            .map(|row| row.value)
    }

    /// The startup check (plan 34 §1 rule 5): each entry point dimension has a cell row with a known owner and the
    /// entry point's enforcer, and each row names a known enforcer and owner.
    #[must_use]
    pub fn faults(&self) -> Vec<(Option<&'static str>, String)> {
        let mut out = Vec::new();
        for entry in ENTRY_POINTS {
            for dim in entry.dimensions {
                match self.rows.get(&LimitKey::new(entry.resource, CELL, ANY, dim)) {
                    None => out.push((Some(entry.id), format!("{}: {dim} has no cell row", entry.id))),
                    Some(row) if row.enforcement_id != entry.enforcer => out.push((
                        Some(entry.id),
                        format!("{}: {dim} names enforcer {}", entry.id, row.enforcement_id),
                    )),
                    Some(_) => {}
                }
            }
        }
        for row in self.rows.values() {
            let users: Vec<&'static str> = ENTRY_POINTS
                .iter()
                .filter(|e| e.resource == row.key.resource && e.dimensions.contains(&row.key.dimension.as_str()))
                .map(|e| e.id)
                .collect();
            let bad_enforcer = !ENFORCERS.contains(&row.enforcement_id.as_str());
            let bad_owner = !OWNERS.contains(&row.owner.as_str());
            if bad_enforcer || bad_owner {
                let text = format!("{}: enforcer {} owner {}", row.key, row.enforcement_id, row.owner);
                if users.is_empty() {
                    out.push((None, text.clone()));
                }
                out.extend(users.iter().map(|id| (Some(*id), text.clone())));
            }
        }
        out
    }

    /// The entry points the startup check disables.
    #[must_use]
    pub fn disabled(&self) -> BTreeSet<&'static str> {
        self.faults().into_iter().filter_map(|(id, _)| id).collect()
    }

    /// The row that bounds `key`: its exact row, else the row for every scope of its type.
    fn bound(&self, key: &LimitKey) -> Option<&LimitRow> {
        self.rows.get(key).or_else(|| {
            self.rows
                .get(&LimitKey::new(&key.resource, &key.scope_type, ANY, &key.dimension))
        })
    }

    /// For each scope of the chain with a bound on `dimension` of `resource`: the key its use counts on (the scope's
    /// own id, so a `*` row bounds each scope apart) and the row.
    fn bounds(&self, resource: &str, dimension: &str, chain: &[Scope]) -> Vec<(LimitKey, &LimitRow)> {
        chain
            .iter()
            .filter_map(|scope| {
                let key = LimitKey::new(resource, &scope.kind, &scope.id, dimension);
                self.bound(&key).map(|row| (key, row))
            })
            .collect()
    }

    /// Sets the row at `key` to `value`, or removes it with `None`. A new row copies `template`.
    ///
    /// # Errors
    /// The actor may not make this change, or `reason` is empty.
    pub fn change(
        &mut self,
        key: &LimitKey,
        value: Option<u64>,
        template: Option<&LimitRow>,
        actor: &Actor,
        reason: &str,
    ) -> Result<u64, ChangeError> {
        let (user, may_raise) = match actor {
            Actor::Agent { .. } => return Err(ChangeError::AgentRefused),
            Actor::Person { user_id, may_raise } => (user_id, *may_raise),
        };
        if reason.trim().is_empty() {
            return Err(ChangeError::NoReason);
        }
        let old = self.rows.get(key).map(|row| row.value);
        let raises = match (old, value) {
            (Some(old), Some(new)) => new > old,
            (None, Some(_)) => true,
            (_, None) => false,
        };
        if raises && !may_raise {
            return Err(ChangeError::NotAllowedToRaise);
        }
        let revision = self.rows.get(key).map_or(0, |row| row.revision) + 1;
        match value {
            None => {
                self.rows.remove(key);
            }
            Some(value) => {
                let base = self.rows.get(key).cloned().or_else(|| template.cloned());
                let mut row = base.unwrap_or(LimitRow {
                    key: key.clone(),
                    revision: 0,
                    setting_key: String::new(),
                    unit: "count".into(),
                    window_ms: 0,
                    owner: "Platform".into(),
                    enforcement_id: "limits.Ledger".into(),
                    value,
                });
                row.key = key.clone();
                row.value = value;
                row.revision = revision;
                self.rows.insert(key.clone(), row);
            }
        }
        self.audit.push(format!(
            "{key} {} -> {} rev={revision} by={user} reason={reason}",
            old.map_or("none".to_string(), |v| v.to_string()),
            value.map_or("none".to_string(), |v| v.to_string())
        ));
        Ok(revision)
    }

    #[must_use]
    pub fn audit(&self) -> &[String] {
        &self.audit
    }
}

/// One scope of a reservation chain: `cell`, `project`, `run`, ...
#[derive(Clone, Debug, PartialEq, Eq, Hash)]
pub struct Scope {
    pub kind: String,
    pub id: String,
}

impl Scope {
    #[must_use]
    pub fn new(kind: &str, id: &str) -> Self {
        Self {
            kind: kind.into(),
            id: id.into(),
        }
    }

    /// The deployment's cell.
    #[must_use]
    pub fn cell() -> Self {
        Self::new(CELL, ANY)
    }
}

/// What a reservation asks for in one dimension: work, released by [`Ledger::release`], and a settlement reserve,
/// released only by [`Ledger::settle`].
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub struct Ask {
    pub dimension: &'static str,
    pub work: u64,
    pub settle: u64,
}

impl Ask {
    #[must_use]
    pub fn work(dimension: &'static str, work: u64) -> Self {
        Self {
            dimension,
            work,
            settle: 0,
        }
    }
}

#[derive(Clone, Debug, PartialEq, Eq)]
struct Charge {
    key: LimitKey,
    work: u64,
    settle: u64,
    windowed: bool,
}

/// An admitted reservation.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Booking {
    pub id: String,
    pub entry: &'static str,
    pub effect_key: String,
    /// True when an earlier reservation with the same effect key answered, with no new charge.
    pub replayed: bool,
    fingerprint: String,
    charges: Vec<Charge>,
    released: bool,
}

/// Why a reservation was refused.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Refusal {
    /// The startup check disabled the entry point.
    Disabled(&'static str),
    /// No row bounds this dimension, or the entry point does not charge it.
    NoLimit { resource: String, dimension: String },
    /// The row has no room.
    Full {
        key: LimitKey,
        held: u64,
        ask: u64,
        limit: u64,
    },
    /// The effect key was booked before with another ask.
    KeyReused(String),
    /// No open booking has this id.
    Unknown(String),
    /// Only the entry point's enforcer settles its bookings.
    NotOwner,
}

impl fmt::Display for Refusal {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::Disabled(id) => write!(f, "{id} is disabled: its resource limits are incomplete"),
            Self::NoLimit { resource, dimension } => write!(f, "no resource limit for {resource}/{dimension}"),
            Self::Full { key, held, ask, limit } => write!(f, "{key} is full: {held} held, {ask} asked, limit {limit}"),
            Self::KeyReused(key) => write!(f, "effect key {key} was booked with another ask"),
            Self::Unknown(id) => write!(f, "no open booking {id}"),
            Self::NotOwner => f.write_str("only the enforcer settles its bookings"),
        }
    }
}

impl std::error::Error for Refusal {}

#[derive(Debug, Default)]
struct State {
    catalog: Catalog,
    held: HashMap<LimitKey, u64>,
    /// Window start and uses in it, for rate rows.
    windows: HashMap<LimitKey, (i64, u64)>,
    bookings: HashMap<String, Booking>,
    by_key: HashMap<String, String>,
    next: u64,
}

/// The admission ledger: reservations against the catalog, all or none under one lock.
#[derive(Debug, Default)]
pub struct Ledger {
    state: Mutex<State>,
}

fn lock(mutex: &Mutex<State>) -> MutexGuard<'_, State> {
    mutex.lock().unwrap_or_else(PoisonError::into_inner)
}

impl Ledger {
    #[must_use]
    pub fn new(catalog: Catalog) -> Self {
        Self {
            state: Mutex::new(State {
                catalog,
                ..State::default()
            }),
        }
    }

    /// A ledger on the seed catalog.
    ///
    /// # Errors
    /// The seed file does not parse.
    pub fn seed() -> Result<Self, String> {
        Catalog::seed().map(Self::new)
    }

    /// A copy of the catalog in force.
    #[must_use]
    pub fn catalog(&self) -> Catalog {
        lock(&self.state).catalog.clone()
    }

    /// Changes the catalog ([`Catalog::change`]). It applies to new admissions only.
    ///
    /// # Errors
    /// The actor may not make this change.
    pub fn change(&self, key: &LimitKey, value: Option<u64>, actor: &Actor, reason: &str) -> Result<u64, ChangeError> {
        let mut state = lock(&self.state);
        let template = state
            .catalog
            .rows
            .values()
            .find(|row| row.key.resource == key.resource && row.key.dimension == key.dimension)
            .cloned();
        state.catalog.change(key, value, template.as_ref(), actor, reason)
    }

    /// Reserves `asks` for `entry` in each scope of `chain`. A non-empty `effect_key` booked before returns that
    /// booking with no new charge.
    ///
    /// # Errors
    /// A [`Refusal`]; nothing is charged then.
    pub fn reserve(
        &self,
        entry: &EntryPoint,
        chain: &[Scope],
        asks: &[Ask],
        effect_key: &str,
        now: i64,
    ) -> Result<Booking, Refusal> {
        let mut state = lock(&self.state);
        if state.catalog.disabled().contains(entry.id) {
            return Err(Refusal::Disabled(entry.id));
        }
        let fingerprint = format!("{}|{chain:?}|{asks:?}", entry.id);
        if !effect_key.is_empty() {
            if let Some(found) = state.by_key.get(effect_key).and_then(|id| state.bookings.get(id)) {
                if found.fingerprint != fingerprint {
                    return Err(Refusal::KeyReused(effect_key.to_string()));
                }
                let mut again = found.clone();
                again.replayed = true;
                return Ok(again);
            }
        }
        let mut charges = Vec::new();
        for ask in asks {
            let no_limit = || Refusal::NoLimit {
                resource: entry.resource.to_string(),
                dimension: ask.dimension.to_string(),
            };
            if !entry.dimensions.contains(&ask.dimension) {
                return Err(no_limit());
            }
            let rows = state.catalog.bounds(entry.resource, ask.dimension, chain);
            if !rows.iter().any(|(key, _)| key.scope_type == CELL) {
                return Err(no_limit());
            }
            let amount = ask.work.saturating_add(ask.settle);
            for (key, row) in rows {
                let windowed = row.window_ms > 0;
                let held = if windowed {
                    match state.windows.get(&key) {
                        Some((start, used)) if now < start.saturating_add(row.window_ms) => *used,
                        _ => 0,
                    }
                } else {
                    state.held.get(&key).copied().unwrap_or(0)
                };
                if held.saturating_add(amount) > row.value {
                    return Err(Refusal::Full {
                        key,
                        held,
                        ask: amount,
                        limit: row.value,
                    });
                }
                charges.push((key, row.window_ms, *ask));
            }
        }
        let mut applied = Vec::new();
        for (key, window_ms, ask) in charges {
            let amount = ask.work.saturating_add(ask.settle);
            if window_ms > 0 {
                let start = now - now.rem_euclid(window_ms);
                let slot = state.windows.entry(key.clone()).or_insert((start, 0));
                if now >= slot.0.saturating_add(window_ms) {
                    *slot = (start, 0);
                }
                slot.1 += amount;
            } else {
                *state.held.entry(key.clone()).or_default() += amount;
            }
            applied.push(Charge {
                key,
                work: ask.work,
                settle: ask.settle,
                windowed: window_ms > 0,
            });
        }
        state.next += 1;
        let booking = Booking {
            id: format!("B{:08}", state.next),
            entry: entry.id,
            effect_key: effect_key.to_string(),
            replayed: false,
            fingerprint,
            charges: applied,
            released: false,
        };
        if !effect_key.is_empty() {
            state.by_key.insert(effect_key.to_string(), booking.id.clone());
        }
        state.bookings.insert(booking.id.clone(), booking.clone());
        Ok(booking)
    }

    /// Returns the work part of a booking. Rate uses and the settlement reserve stay. A booking with no settlement
    /// reserve closes. A second release does nothing.
    pub fn release(&self, booking_id: &str) {
        let mut state = lock(&self.state);
        let Some(mut booking) = state.bookings.remove(booking_id) else {
            return;
        };
        if !booking.released {
            for charge in booking.charges.iter().filter(|c| !c.windowed) {
                if let Some(held) = state.held.get_mut(&charge.key) {
                    *held = held.saturating_sub(charge.work);
                }
            }
            booking.released = true;
        }
        if booking.charges.iter().any(|c| c.settle > 0 && !c.windowed) {
            state.bookings.insert(booking.id.clone(), booking);
        } else {
            state.by_key.remove(&booking.effect_key);
        }
    }

    /// Returns the settlement reserve of a released booking, with the proof of its enforcer, and closes it.
    ///
    /// # Errors
    /// No open booking has this id, or `enforcer` is not the entry point's.
    pub fn settle(&self, booking_id: &str, enforcer: &str) -> Result<(), Refusal> {
        let mut state = lock(&self.state);
        let booking = state
            .bookings
            .get(booking_id)
            .ok_or_else(|| Refusal::Unknown(booking_id.to_string()))?;
        let owner = ENTRY_POINTS.iter().find(|e| e.id == booking.entry).map(|e| e.enforcer);
        if owner != Some(enforcer) {
            return Err(Refusal::NotOwner);
        }
        let Some(booking) = state.bookings.remove(booking_id) else {
            return Err(Refusal::Unknown(booking_id.to_string()));
        };
        for charge in booking.charges.iter().filter(|c| !c.windowed) {
            let back = if booking.released {
                charge.settle
            } else {
                charge.work + charge.settle
            };
            if let Some(held) = state.held.get_mut(&charge.key) {
                *held = held.saturating_sub(back);
            }
        }
        state.by_key.remove(&booking.effect_key);
        Ok(())
    }

    /// The use held now at `key`: concurrency held, or uses in the current window.
    #[must_use]
    pub fn held(&self, key: &LimitKey) -> u64 {
        let state = lock(&self.state);
        state
            .held
            .get(key)
            .copied()
            .or_else(|| state.windows.get(key).map(|(_, used)| *used))
            .unwrap_or(0)
    }

    /// The rows whose held use is over their value, after a decrease: drain or fence this use.
    #[must_use]
    pub fn over_bound(&self) -> Vec<LimitKey> {
        let state = lock(&self.state);
        let mut out: Vec<LimitKey> = state
            .held
            .iter()
            .filter(|(key, held)| state.catalog.bound(key).is_none_or(|row| **held > row.value))
            .filter(|(_, held)| **held > 0)
            .map(|(key, _)| key.clone())
            .collect();
        out.sort();
        out
    }

    /// The open bookings.
    #[must_use]
    pub fn open(&self) -> usize {
        lock(&self.state).bookings.len()
    }
}
