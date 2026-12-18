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

//! Critical errors and kill switches (plan 16 §1).
//!
//! - [`ErrorRecord`]: the one error shape of §1.2, with a closed [`ErrorClass`] list.
//! - [`set_switch`] and [`clear_switch`]: the `AgentKillSwitch` rows of §1.3. Each change appends an
//!   `ops.switch.set` or `ops.switch.clear` event with actor, reason and generation to the [`crate::audit`] chain. Only an [`Actor::Operator`] or the
//!   [`Actor::IncidentService`] can change them. An agent actor gets [`OpsRefusal::NotAuthorized`].
//! - [`admit`] and [`renew`]: each effect needs a [`Permit`]. The most restrictive active switch wins. A permit lives
//!   at most [`PERMIT_MS`], so a new switch stops an open stream within one second.
//! - [`on_secret_match`]: the S0 path. It freezes the project, its landing and its egress, and opens the incident, in
//!   one transaction. It keeps only the HMAC of the value.
//! - [`record_crash`]: two distinct crashed attempts quarantine a run (§1.4).
//! - [`Breaker`]: one circuit breaker per endpoint, adapter or node (§1.4).
//! - [`close_incident`]: an S0 or S1 incident needs a postmortem link before it closes (§1.5).
//!
//! Time is the server's clock in milliseconds, passed in.

use std::collections::VecDeque;

use moqui_core::entity::{EntityFacade, EntityValue};
use moqui_lib::error::Error;
use moqui_lib::object::Value;

use crate::support::{in_tx, int_of, stamp, text_of};

pub(crate) const SWITCH: &str = "moqui.agent.code.AgentKillSwitch";
pub(crate) const CRASH: &str = "moqui.agent.code.AgentRunCrash";
pub(crate) const INCIDENT: &str = "moqui.monitor.MonitorIncident";
const RUN: &str = "moqui.agent.AgentRun";

/// The maximum life of a permit (§1.3).
pub const PERMIT_MS: i64 = 1_000;
/// Distinct crashed attempts that quarantine a run (§1.4).
pub const QUARANTINE_CRASHES: usize = 2;
/// The scope ID that matches every target.
pub const ALL: &str = "*";

const AUDIT_KEY: &[u8] = b"moqui.code.ops.incident.v1";

/// The severity levels of §1.1.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord)]
pub enum Severity {
    S0,
    S1,
    S2,
    S3,
}

impl Severity {
    #[must_use]
    pub const fn as_str(self) -> &'static str {
        match self {
            Self::S0 => "S0",
            Self::S1 => "S1",
            Self::S2 => "S2",
            Self::S3 => "S3",
        }
    }

    #[must_use]
    pub fn parse(text: &str) -> Option<Self> {
        [Self::S0, Self::S1, Self::S2, Self::S3]
            .into_iter()
            .find(|s| s.as_str() == text)
    }

    /// The `MonitorIncident.severity` word that the Monitor views read.
    #[must_use]
    pub const fn monitor_word(self) -> &'static str {
        match self {
            Self::S0 => "critical",
            Self::S1 => "major",
            Self::S2 | Self::S3 => "minor",
        }
    }

    /// S0 and S1 need a postmortem (§1.5).
    #[must_use]
    pub const fn needs_postmortem(self) -> bool {
        matches!(self, Self::S0 | Self::S1)
    }
}

macro_rules! closed_list {
    ($(#[$m:meta])* $name:ident { $($variant:ident => $text:literal),+ $(,)? }) => {
        $(#[$m])*
        #[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord)]
        pub enum $name { $($variant),+ }

        impl $name {
            pub const ALL: &'static [Self] = &[$(Self::$variant),+];

            #[must_use]
            pub const fn as_str(self) -> &'static str {
                match self { $(Self::$variant => $text),+ }
            }

            /// `None` for a word outside the closed list.
            #[must_use]
            pub fn parse(text: &str) -> Option<Self> {
                Self::ALL.iter().copied().find(|v| v.as_str() == text)
            }
        }
    };
}

closed_list!(
    /// The closed error class list of §1.2.
    ErrorClass {
        ProviderRate => "provider.rate",
        ProviderDown => "provider.down",
        RunnerCrash => "runner.crash",
        RunnerOom => "runner.oom",
        NodeLost => "node.lost",
        StorageFull => "storage.full",
        EgressDenied => "egress.denied",
        SecretExposed => "secret.exposed",
        AuditBreak => "audit.break",
        LandingUnverified => "landing.unverified",
        RolloutAbort => "rollout.abort",
        LimitExceeded => "limit.exceeded",
        Internal => "internal",
    }
);

closed_list!(
    /// The error scope of §1.2.
    ErrorScope {
        Step => "step",
        Run => "run",
        Session => "session",
        Node => "node",
        Pool => "pool",
        Cell => "cell",
        Fleet => "fleet",
    }
);

closed_list!(
    /// Can the work retry (§1.2).
    Retryable {
        Yes => "yes",
        No => "no",
        AfterApproval => "after-approval",
    }
);

closed_list!(
    /// The kill switch scopes of §1.3, most restrictive first. [`admit`] reports the first one that denies.
    SwitchScope {
        Fleet => "fleet",
        Cell => "cell",
        Project => "project",
        EgressLockdown => "egressLockdown",
        LandingHold => "landingHold",
        Driver => "driver",
        Provider => "provider",
        Model => "model",
        Tool => "tool",
    }
);

/// Typed evidence: a cause, an event range and resource IDs. No free text, no values.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct Evidence {
    pub cause: Option<ErrorClass>,
    pub event_from: Option<i64>,
    pub event_to: Option<i64>,
    pub resource_ids: Vec<String>,
}

/// The one error shape of §1.2.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ErrorRecord {
    pub scope: ErrorScope,
    pub class: ErrorClass,
    pub retryable: Retryable,
    pub evidence: Evidence,
    pub incident_id: Option<String>,
}

impl ErrorRecord {
    /// The default retry rule of a class. A secret or an audit break never retries by itself.
    #[must_use]
    pub const fn new(scope: ErrorScope, class: ErrorClass) -> Self {
        let retryable = match class {
            ErrorClass::ProviderRate | ErrorClass::ProviderDown | ErrorClass::NodeLost | ErrorClass::RunnerCrash => {
                Retryable::Yes
            }
            ErrorClass::SecretExposed | ErrorClass::AuditBreak | ErrorClass::LandingUnverified => {
                Retryable::AfterApproval
            }
            _ => Retryable::No,
        };
        Self {
            scope,
            class,
            retryable,
            evidence: Evidence {
                cause: None,
                event_from: None,
                event_to: None,
                resource_ids: Vec::new(),
            },
            incident_id: None,
        }
    }
}

/// Who asks for a change. The caller derives it from the authenticated identity, never from the request.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Actor {
    Operator(String),
    IncidentService,
    Agent(String),
}

impl Actor {
    fn name(&self) -> Option<String> {
        match self {
            Self::Operator(id) => Some(format!("operator:{id}")),
            Self::IncidentService => Some("incident-service".to_owned()),
            Self::Agent(_) => None,
        }
    }
}

/// Why an operations call is refused.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum OpsRefusal {
    /// The actor has no switch or incident route.
    NotAuthorized,
    /// An S0 freeze stays until its incident records recovery checks.
    RecoveryUnchecked { incident_id: String },
    /// An S0 or S1 incident needs a postmortem link before it closes.
    PostmortemMissing,
    /// No such switch or incident.
    Missing,
}

impl OpsRefusal {
    #[must_use]
    pub const fn code(&self) -> &'static str {
        match self {
            Self::NotAuthorized => "NotAuthorized",
            Self::RecoveryUnchecked { .. } => "RecoveryUnchecked",
            Self::PostmortemMissing => "PostmortemMissing",
            Self::Missing => "Missing",
        }
    }
}

/// A kind of effect that needs a permit.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Effect {
    StartRun,
    /// A step of a running run: a turn, a resume.
    Continue,
    ModelCall,
    ToolCall {
        tool: String,
    },
    Publish,
    Outbound,
}

/// Where an effect runs. Empty fields match only an [`ALL`] switch.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct Target {
    pub cell: String,
    pub project: String,
    pub driver: String,
    pub provider: String,
    pub model: String,
}

/// One switch row.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Switch {
    pub scope: SwitchScope,
    pub scope_id: String,
    pub reason: String,
    pub set_by: String,
    pub generation: i64,
    pub incident_id: Option<String>,
}

impl Switch {
    /// Does this active switch deny `effect` at `target` (the table of §1.3)?
    #[must_use]
    pub fn denies(&self, effect: &Effect, target: &Target) -> bool {
        let hit = |id: &str| self.scope_id == ALL || (!id.is_empty() && self.scope_id == id);
        match self.scope {
            SwitchScope::Fleet => true,
            SwitchScope::Cell => hit(&target.cell),
            SwitchScope::Project => hit(&target.project),
            SwitchScope::Driver => hit(&target.driver) && matches!(effect, Effect::StartRun | Effect::ModelCall),
            SwitchScope::Provider => hit(&target.provider) && matches!(effect, Effect::StartRun | Effect::ModelCall),
            SwitchScope::Model => hit(&target.model) && matches!(effect, Effect::StartRun | Effect::ModelCall),
            SwitchScope::Tool => matches!(effect, Effect::ToolCall { tool } if hit(tool)),
            SwitchScope::LandingHold => hit(&target.project) && *effect == Effect::Publish,
            SwitchScope::EgressLockdown => hit(&target.project) && *effect == Effect::Outbound,
        }
    }
}

/// The most restrictive active switch that denies `effect` at `target`.
#[must_use]
pub fn deciding<'a>(switches: &'a [Switch], effect: &Effect, target: &Target) -> Option<&'a Switch> {
    switches
        .iter()
        .filter(|s| s.denies(effect, target))
        .min_by_key(|s| (s.scope, s.generation))
}

/// The right to do one effect of one attempt until `expire_ms`.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Permit {
    pub effect: Effect,
    pub attempt: String,
    /// The switch generation the check read.
    pub generation: i64,
    pub expire_ms: i64,
}

impl Permit {
    /// The receiver check before each protected step. The deadline is strict.
    #[must_use]
    pub const fn live(&self, now: i64) -> bool {
        now < self.expire_ms
    }
}

/// A refused admission: the switch that decided it.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Denied {
    pub scope: SwitchScope,
    pub scope_id: String,
    pub generation: i64,
}

fn switch_of(row: &EntityValue) -> Option<Switch> {
    Some(Switch {
        scope: SwitchScope::parse(&text_of(row, "scopeKind")?)?,
        scope_id: text_of(row, "scopeId")?,
        reason: text_of(row, "reason").unwrap_or_default(),
        set_by: text_of(row, "setBy").unwrap_or_default(),
        generation: int_of(row, "generation").unwrap_or_default(),
        incident_id: text_of(row, "incidentId"),
    })
}

/// The current generation: the highest generation of any switch row. Every change raises it.
///
/// # Errors
///
/// A database error.
pub fn generation(facade: &EntityFacade) -> Result<i64, Error> {
    let top = facade
        .find(SWITCH)?
        .order_by("generation", true)
        .limit(1)
        .disable_authz()
        .list()?;
    Ok(top.get(0).and_then(|row| int_of(row, "generation")).unwrap_or(0))
}

/// The active switches, most restrictive first.
///
/// # Errors
///
/// A database error.
pub fn active(facade: &EntityFacade) -> Result<Vec<Switch>, Error> {
    let rows = facade
        .find(SWITCH)?
        .eq("active", Value::string("Y"))
        .disable_authz()
        .list()?;
    let mut out: Vec<Switch> = rows.iter().filter_map(switch_of).collect();
    out.sort_by(|a, b| (a.scope, &a.scope_id).cmp(&(b.scope, &b.scope_id)));
    Ok(out)
}

fn lock_switch(facade: &EntityFacade, scope: SwitchScope, id: &str) -> Result<Option<EntityValue>, Error> {
    facade
        .find(SWITCH)?
        .eq("scopeKind", Value::string(scope.as_str()))
        .eq("scopeId", Value::string(id))
        .for_update(true)
        .disable_authz()
        .one()
}

/// Lock every switch row in key order, so a change and a check do not pass each other. Returns the next generation.
fn lock_all(facade: &EntityFacade) -> Result<i64, Error> {
    let rows = facade
        .find(SWITCH)?
        .order_by("scopeKind", false)
        .order_by("scopeId", false)
        .for_update(true)
        .disable_authz()
        .list()?;
    Ok(rows.iter().filter_map(|r| int_of(r, "generation")).max().unwrap_or(0) + 1)
}

fn put_switch(
    facade: &EntityFacade,
    by: &str,
    scope: SwitchScope,
    id: &str,
    reason: &str,
    incident: Option<&str>,
    now: i64,
) -> Result<i64, Error> {
    // Serialize all switch mutations on the single `ops` audit stream row first so concurrent changes on an empty
    // AgentKillSwitch table still receive strictly monotonic global generations on PostgreSQL.
    crate::audit::lock_stream(facade, crate::audit::OPS)?;
    let next = lock_all(facade)?;
    let (mut row, fresh) = match lock_switch(facade, scope, id)? {
        Some(row) => (row, false),
        None => {
            let mut row = facade.make_value(SWITCH)?;
            row.set("scopeKind", Value::string(scope.as_str()));
            row.set("scopeId", Value::string(id));
            (row, true)
        }
    };
    row.set("active", Value::string("Y"));
    row.set("reason", Value::string(reason));
    row.set("setBy", Value::string(by));
    row.set("setDate", stamp(now));
    row.set("clearedBy", Value::Null);
    row.set("clearedDate", Value::Null);
    row.set("incidentId", incident.map_or(Value::Null, Value::string));
    row.set("generation", Value::I64(next));
    if fresh {
        row.create(facade)?;
    } else {
        row.update(facade)?;
    }
    crate::audit::append(
        facade,
        crate::audit::OPS,
        "ops.switch.set",
        &serde_json::json!({
            "scopeKind": scope.as_str(),
            "scopeId": id,
            "actor": by,
            "reason": reason,
            "generation": next,
            "incidentId": incident,
        }),
        now,
    )?;
    Ok(next)
}

/// Set a switch. Returns the new generation.
///
/// # Errors
///
/// A database error.
pub fn set_switch(
    facade: &EntityFacade,
    actor: &Actor,
    scope: SwitchScope,
    id: &str,
    reason: &str,
    now: i64,
) -> Result<Result<i64, OpsRefusal>, Error> {
    let Some(by) = actor.name() else {
        return Ok(Err(OpsRefusal::NotAuthorized));
    };
    let _audit = crate::audit::stream_lock();
    crate::audit::ensure_head(facade, crate::audit::OPS)?;
    in_tx(facade, SWITCH, || {
        put_switch(facade, &by, scope, id, reason, None, now).map(Ok)
    })
}

/// Clear a switch. A switch that an S0 incident set stays until that incident has a `recoveredDate`, and only an
/// operator clears it. Returns the new generation.
///
/// # Errors
///
/// A database error.
pub fn clear_switch(
    facade: &EntityFacade,
    actor: &Actor,
    scope: SwitchScope,
    id: &str,
    now: i64,
) -> Result<Result<i64, OpsRefusal>, Error> {
    let Some(by) = actor.name() else {
        return Ok(Err(OpsRefusal::NotAuthorized));
    };
    let _audit = crate::audit::stream_lock();
    crate::audit::ensure_head(facade, crate::audit::OPS)?;
    in_tx(facade, SWITCH, || {
        crate::audit::lock_stream(facade, crate::audit::OPS)?;
        let next = lock_all(facade)?;
        let Some(mut row) = lock_switch(facade, scope, id)? else {
            return Ok(Err(OpsRefusal::Missing));
        };
        if let Some(incident_id) = text_of(&row, "incidentId") {
            if !matches!(actor, Actor::Operator(_)) {
                return Ok(Err(OpsRefusal::NotAuthorized));
            }
            let incident = facade
                .find(INCIDENT)?
                .eq("monitorIncidentId", Value::string(&incident_id))
                .disable_authz()
                .one()?;
            let s0 =
                incident.as_ref().and_then(|i| text_of(i, "opsSeverity")).as_deref() == Some(Severity::S0.as_str());
            if s0 && incident.as_ref().and_then(|i| text_of(i, "recoveredDate")).is_none() {
                return Ok(Err(OpsRefusal::RecoveryUnchecked { incident_id }));
            }
        }
        row.set("active", Value::string("N"));
        row.set("clearedBy", Value::string(&by));
        row.set("clearedDate", stamp(now));
        row.set("generation", Value::I64(next));
        row.update(facade)?;
        crate::audit::append(
            facade,
            crate::audit::OPS,
            "ops.switch.clear",
            &serde_json::json!({
                "scopeKind": scope.as_str(),
                "scopeId": id,
                "actor": by,
                "generation": next,
                "incidentId": text_of(&row, "incidentId"),
            }),
            now,
        )?;
        Ok(Ok(next))
    })
}

fn check(facade: &EntityFacade, effect: &Effect, target: &Target) -> Result<(i64, Option<Denied>), Error> {
    let generation = generation(facade)?;
    let switches = active(facade)?;
    let denied = deciding(&switches, effect, target).map(|s| Denied {
        scope: s.scope,
        scope_id: s.scope_id.clone(),
        generation: s.generation,
    });
    Ok((generation, denied))
}

/// Admit one effect of one attempt at `now`. The most restrictive active switch decides.
///
/// # Errors
///
/// A database error.
pub fn admit(
    facade: &EntityFacade,
    effect: Effect,
    target: &Target,
    attempt: &str,
    now: i64,
) -> Result<Result<Permit, Denied>, Error> {
    let (generation, denied) = check(facade, &effect, target)?;
    if let Some(denied) = denied {
        return Ok(Err(denied));
    }
    Ok(Ok(Permit {
        effect,
        attempt: attempt.to_owned(),
        generation,
        expire_ms: now + PERMIT_MS,
    }))
}

/// Renew a live permit for another [`PERMIT_MS`]. An expired permit does not renew: the caller admits again after
/// it settles the effect. A changed generation checks the switches again.
///
/// # Errors
///
/// A database error.
pub fn renew(
    facade: &EntityFacade,
    permit: &Permit,
    target: &Target,
    now: i64,
) -> Result<Result<Permit, Option<Denied>>, Error> {
    if !permit.live(now) {
        return Ok(Err(None));
    }
    let (generation, denied) = check(facade, &permit.effect, target)?;
    if let Some(denied) = denied {
        return Ok(Err(Some(denied)));
    }
    Ok(Ok(Permit {
        generation,
        expire_ms: now + PERMIT_MS,
        ..permit.clone()
    }))
}

/// The HMAC that an incident keeps in place of a secret.
#[must_use]
pub fn secret_hmac(value: &str) -> String {
    moqui_lib::codec::hex_encode(&moqui_lib::sigv4::hmac(AUDIT_KEY, value))
}

/// The S0 result: the output is withheld and the project is frozen.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Freeze {
    pub incident_id: String,
    pub generation: i64,
}

/// Screen one output before storage or delivery. On a match, run [`on_secret_match`] and return the freeze. The
/// caller drops the output: it reaches no model, log or client.
///
/// # Errors
///
/// A database error.
pub fn screen_output(
    facade: &EntityFacade,
    text: &str,
    held: &[String],
    project: &str,
    run: &str,
    now: i64,
) -> Result<Option<Freeze>, Error> {
    if !crate::egress::scan::holds(text, held) {
        return Ok(None);
    }
    let matched = held
        .iter()
        .find(|v| crate::egress::scan::holds(text, std::slice::from_ref(*v)))
        .map_or(text, String::as_str);
    on_secret_match(facade, project, run, matched, now).map(Some)
}

/// The S0 path of §1.3: freeze the project, its landing and its egress, and open the incident, in one transaction.
/// Only typed fields and the HMAC of the value are stored.
///
/// # Errors
///
/// A database error.
pub fn on_secret_match(
    facade: &EntityFacade,
    project: &str,
    run: &str,
    value: &str,
    now: i64,
) -> Result<Freeze, Error> {
    let hmac = secret_hmac(value);
    let resources = format!("project:{project} run:{run}");
    let _audit = crate::audit::stream_lock();
    crate::audit::ensure_head(facade, crate::audit::OPS)?;
    in_tx(facade, SWITCH, || {
        let incident_id = open_incident(
            facade,
            &IncidentFields {
                severity: Severity::S0,
                class: ErrorClass::SecretExposed,
                scope: ErrorScope::Run,
                evidence_hmac: &hmac,
                resource_ids: &resources,
            },
            now,
        )?;
        let by = "incident-service";
        let reason = ErrorClass::SecretExposed.as_str();
        let mut generation = 0;
        for scope in [
            SwitchScope::EgressLockdown,
            SwitchScope::LandingHold,
            SwitchScope::Project,
        ] {
            generation = put_switch(facade, by, scope, project, reason, Some(&incident_id), now)?;
        }
        Ok(Freeze {
            incident_id,
            generation,
        })
    })
}

/// The typed fields of a new incident. No free text and no values.
#[derive(Debug, Clone, Copy)]
pub struct IncidentFields<'a> {
    pub severity: Severity,
    pub class: ErrorClass,
    pub scope: ErrorScope,
    pub evidence_hmac: &'a str,
    pub resource_ids: &'a str,
}

/// Open a `MonitorIncident` with typed fields only, in the caller's transaction. Returns its ID.
///
/// # Errors
///
/// A database error.
pub fn open_incident(facade: &EntityFacade, fields: &IncidentFields, now: i64) -> Result<String, Error> {
    let record = ErrorRecord::new(fields.scope, fields.class);
    let mut incident = facade.make_value(INCIDENT)?;
    incident.set_sequenced_id_primary(facade)?;
    let incident_id = text_of(&incident, "monitorIncidentId").ok_or_else(|| Error::new("no incident ID"))?;
    incident.set("title", Value::string(fields.class.as_str()));
    incident.set("severity", Value::string(fields.severity.monitor_word()));
    incident.set("opsSeverity", Value::string(fields.severity.as_str()));
    incident.set("statusId", Value::string("Open"));
    incident.set("source", Value::string("alert"));
    incident.set("incidentScope", Value::string(fields.scope.as_str()));
    incident.set("errorClass", Value::string(fields.class.as_str()));
    incident.set("retryable", Value::string(record.retryable.as_str()));
    if !fields.evidence_hmac.is_empty() {
        incident.set("evidenceHmac", Value::string(fields.evidence_hmac));
    }
    incident.set("resourceIds", Value::string(fields.resource_ids));
    incident.set("onsetDate", stamp(now));
    incident.set("detectedDate", stamp(now));
    incident.set("causeStatus", Value::string("unknown"));
    incident.set("lastUpdated", stamp(now));
    incident.create(facade)?;
    Ok(incident_id)
}

/// Did the incident record its recovery checks?
///
/// # Errors
///
/// A database error.
pub fn recovered(facade: &EntityFacade, incident_id: &str) -> Result<bool, Error> {
    Ok(facade
        .find(INCIDENT)?
        .eq("monitorIncidentId", Value::string(incident_id))
        .disable_authz()
        .one()?
        .is_some_and(|row| text_of(&row, "recoveredDate").is_some()))
}

/// Link the postmortem by its lab-note name (§1.5). Only an operator links it.
///
/// # Errors
///
/// A database error.
pub fn link_postmortem(
    facade: &EntityFacade,
    actor: &Actor,
    incident_id: &str,
    name: &str,
    now: i64,
) -> Result<Result<(), OpsRefusal>, Error> {
    if !matches!(actor, Actor::Operator(_)) {
        return Ok(Err(OpsRefusal::NotAuthorized));
    }
    update_incident(facade, incident_id, |row| {
        row.set("postmortemRef", Value::string(name));
        row.set("lastUpdated", stamp(now));
        Ok(())
    })
}

/// Record that the recovery checks passed. An operator can then clear the S0 freeze.
///
/// # Errors
///
/// A database error.
pub fn record_recovery(
    facade: &EntityFacade,
    actor: &Actor,
    incident_id: &str,
    now: i64,
) -> Result<Result<(), OpsRefusal>, Error> {
    if actor.name().is_none() {
        return Ok(Err(OpsRefusal::NotAuthorized));
    }
    update_incident(facade, incident_id, |row| {
        row.set("recoveredDate", stamp(now));
        row.set("statusId", Value::string("Monitoring"));
        row.set("lastUpdated", stamp(now));
        Ok(())
    })
}

/// Close an incident. An S0 or S1 incident without a postmortem link stays open.
///
/// # Errors
///
/// A database error.
pub fn close_incident(
    facade: &EntityFacade,
    actor: &Actor,
    incident_id: &str,
    now: i64,
) -> Result<Result<(), OpsRefusal>, Error> {
    if !matches!(actor, Actor::Operator(_)) {
        return Ok(Err(OpsRefusal::NotAuthorized));
    }
    update_incident(facade, incident_id, |row| {
        let severity = text_of(row, "opsSeverity").as_deref().and_then(Severity::parse);
        if severity.is_some_and(Severity::needs_postmortem) && text_of(row, "postmortemRef").is_none() {
            return Err(OpsRefusal::PostmortemMissing);
        }
        row.set("statusId", Value::string("Resolved"));
        row.set("resolvedDate", stamp(now));
        row.set("lastUpdated", stamp(now));
        Ok(())
    })
}

fn update_incident(
    facade: &EntityFacade,
    incident_id: &str,
    change: impl FnOnce(&mut EntityValue) -> Result<(), OpsRefusal>,
) -> Result<Result<(), OpsRefusal>, Error> {
    in_tx(facade, INCIDENT, || {
        let Some(mut row) = facade
            .find(INCIDENT)?
            .eq("monitorIncidentId", Value::string(incident_id))
            .for_update(true)
            .disable_authz()
            .one()?
        else {
            return Ok(Err(OpsRefusal::Missing));
        };
        if let Err(refusal) = change(&mut row) {
            return Ok(Err(refusal));
        }
        row.update(facade)?;
        Ok(Ok(()))
    })
}

/// What happens to a run after a crash.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum CrashVerdict {
    /// Restart from the last verified checkpoint.
    Restart,
    /// No automatic start. A person opens, retries or discards the run.
    Quarantine,
}

/// Count a crashed attempt. The same attempt counts once. At [`QUARANTINE_CRASHES`] distinct attempts the run is
/// quarantined and `AgentRun.quarantined` is set.
///
/// # Errors
///
/// A database error.
pub fn record_crash(
    facade: &EntityFacade,
    run: &str,
    attempt: &str,
    class: ErrorClass,
    now: i64,
) -> Result<CrashVerdict, Error> {
    in_tx(facade, CRASH, || {
        let seen = facade
            .find(CRASH)?
            .eq("runId", Value::string(run))
            .eq("attemptId", Value::string(attempt))
            .disable_authz()
            .one()?;
        if seen.is_none() {
            let mut row = facade.make_value(CRASH)?;
            row.set("runId", Value::string(run));
            row.set("attemptId", Value::string(attempt));
            row.set("errorClass", Value::string(class.as_str()));
            row.set("crashDate", stamp(now));
            row.create(facade)?;
        }
        let count = facade
            .find(CRASH)?
            .eq("runId", Value::string(run))
            .disable_authz()
            .list()?
            .len();
        if count < QUARANTINE_CRASHES {
            return Ok(CrashVerdict::Restart);
        }
        if let Some(mut row) = facade
            .find(RUN)?
            .eq("agentRunId", Value::string(run))
            .for_update(true)
            .disable_authz()
            .one()?
        {
            row.set("quarantined", Value::string("Y"));
            row.update(facade)?;
        }
        Ok(CrashVerdict::Quarantine)
    })
}

/// May the scheduler start this run by itself? A quarantined run needs a person.
///
/// # Errors
///
/// A database error.
pub fn auto_start_allowed(facade: &EntityFacade, run: &str) -> Result<bool, Error> {
    let crashes = facade
        .find(CRASH)?
        .eq("runId", Value::string(run))
        .disable_authz()
        .list()?
        .len();
    Ok(crashes < QUARANTINE_CRASHES)
}

/// A breaker answer.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Gate {
    Allow,
    /// The one probe call after the open time.
    Probe,
    Deny,
}

/// One circuit breaker (§1.4): open after `threshold` failures in `window_ms`; one probe after `cool_ms`.
#[derive(Debug, Clone)]
pub struct Breaker {
    threshold: usize,
    window_ms: i64,
    cool_ms: i64,
    failures: VecDeque<i64>,
    opened: Option<i64>,
    probing: bool,
}

impl Default for Breaker {
    fn default() -> Self {
        Self::new(5, 60_000, 30_000)
    }
}

impl Breaker {
    #[must_use]
    pub const fn new(threshold: usize, window_ms: i64, cool_ms: i64) -> Self {
        Self {
            threshold,
            window_ms,
            cool_ms,
            failures: VecDeque::new(),
            opened: None,
            probing: false,
        }
    }

    /// Ask before a call.
    pub fn gate(&mut self, now: i64) -> Gate {
        match self.opened {
            None => Gate::Allow,
            Some(at) if !self.probing && now - at >= self.cool_ms => {
                self.probing = true;
                Gate::Probe
            }
            Some(_) => Gate::Deny,
        }
    }

    pub fn success(&mut self) {
        self.failures.clear();
        self.opened = None;
        self.probing = false;
    }

    pub fn failure(&mut self, now: i64) {
        if self.opened.is_some() {
            // a failed probe opens the breaker again for a full cool time
            self.opened = Some(now);
            self.probing = false;
            return;
        }
        self.failures.push_back(now);
        while self.failures.front().is_some_and(|t| now - t >= self.window_ms) {
            self.failures.pop_front();
        }
        if self.failures.len() >= self.threshold {
            self.opened = Some(now);
            self.failures.clear();
        }
    }

    #[must_use]
    pub const fn is_open(&self) -> bool {
        self.opened.is_some()
    }
}

#[cfg(test)]
mod ops_tests;
