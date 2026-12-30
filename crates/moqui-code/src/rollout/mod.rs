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

//! Blue/green and canary rollouts (plan 16 §3, §4).
//!
//! - [`cohort`]: the SipHash bucket of a project under a per-rollout salt.
//! - [`analysis`]: green against blue in the same window; abort on S0 or a significant regression.
//! - [`gateway`]: `HTTPRoute` weights for targeted stateless paths. Other paths stay on blue.
//! - [`waves`]: waves across cells and the start gates.
//! - [`start`], [`admit`], [`evaluate`]: the `AgentRollout` rows. A run pins its color and digest at admission and
//!   keeps them through retries, restores and a promotion. One rollout runs per cell.
//!
//! Time is the server's clock in milliseconds, passed in.

pub mod analysis;
pub mod cohort;
pub mod gateway;
pub mod waves;

use moqui_core::entity::{EntityFacade, EntityValue};
use moqui_lib::error::Error;
use moqui_lib::object::Value;

use crate::ops::{self, ErrorClass, ErrorScope, IncidentFields, Severity};
use crate::support::{in_tx, int_of, millis_of, stamp, text_of};
use analysis::{Observation, Verdict};
use cohort::{Color, Tester, BUCKETS};
use waves::{CellHealth, FastPath, StartRefusal};

pub(crate) const ROLLOUT: &str = "moqui.agent.code.AgentRollout";
pub(crate) const TARGET: &str = "moqui.agent.code.AgentRolloutTarget";
pub(crate) const CHECK: &str = "moqui.agent.code.AgentRolloutCheck";
pub(crate) const PIN: &str = "moqui.agent.code.AgentRolloutPin";

const HOUR_MS: i64 = 3_600_000;
/// The floor of a step deadline (§4.3).
pub const MIN_DEADLINE_MS: i64 = 72 * HOUR_MS;

/// What a rollout changes (§2).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Kind {
    Server,
    Image,
    Artifact,
}

impl Kind {
    #[must_use]
    pub const fn as_str(self) -> &'static str {
        match self {
            Self::Server => "server",
            Self::Image => "image",
            Self::Artifact => "artifact",
        }
    }
}

/// Who a step exposes.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Audience {
    Staff,
    OptIn,
    All,
}

/// One row of the §4.3 step table.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Step {
    pub audience: Audience,
    /// Green weight for everyone else, in basis points.
    pub weight_bp: u32,
    pub min_ms: i64,
    pub min_runs: u64,
}

const fn step(audience: Audience, weight_bp: u32, min_h: i64, min_runs: u64) -> Step {
    Step {
        audience,
        weight_bp,
        min_ms: min_h * HOUR_MS,
        min_runs,
    }
}

/// The §4.3 step table. Steps 5 and 6 carry forward the step 4 run floor.
pub const STEPS: [Step; 7] = [
    step(Audience::Staff, 0, 2, 20),
    step(Audience::OptIn, 0, 24, 100),
    step(Audience::All, 100, 24, 200),
    step(Audience::All, 500, 24, 500),
    step(Audience::All, 2_500, 12, 500),
    step(Audience::All, 5_000, 12, 500),
    step(Audience::All, BUCKETS, 0, 0),
];

impl Step {
    /// The stage deadline: the greater of 72 h and twice the minimum bake.
    #[must_use]
    pub fn deadline_ms(self) -> i64 {
        MIN_DEADLINE_MS.max(2 * self.min_ms)
    }

    /// The most junior tester class forced green. Staff from step 1; staff and opt-in testers after.
    #[must_use]
    pub const fn forced(self) -> Tester {
        match self.audience {
            Audience::Staff => Tester::Staff,
            Audience::OptIn | Audience::All => Tester::OptIn,
        }
    }
}

/// The state of a rollout.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Status {
    Active,
    /// The sample deadline passed. New admissions are blue; the cell keeps its last qualified release.
    Held,
    Aborted,
    Promoted,
}

impl Status {
    #[must_use]
    pub const fn as_str(self) -> &'static str {
        match self {
            Self::Active => "active",
            Self::Held => "held",
            Self::Aborted => "aborted",
            Self::Promoted => "promoted",
        }
    }

    #[must_use]
    pub fn parse(text: &str) -> Option<Self> {
        [Self::Active, Self::Held, Self::Aborted, Self::Promoted]
            .into_iter()
            .find(|s| s.as_str() == text)
    }
}

/// What a step evaluation decides.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Decision {
    Wait,
    Advance,
    /// The next step is 100%.
    Promote,
    /// The deadline passed without enough samples.
    Expire,
    Abort(&'static str),
}

/// Decide one step. An abort comes first; time and sample gates come before the deadline.
#[must_use]
pub fn decide(index: usize, elapsed_ms: i64, completed_runs: u64, verdict: &Verdict) -> Decision {
    let step = STEPS[index.min(STEPS.len() - 1)];
    if let Verdict::Abort(metric) = verdict {
        return Decision::Abort(metric);
    }
    if elapsed_ms >= step.min_ms && completed_runs >= step.min_runs && *verdict == Verdict::Pass {
        return if index + 2 >= STEPS.len() {
            Decision::Promote
        } else {
            Decision::Advance
        };
    }
    if elapsed_ms >= step.deadline_ms() {
        return Decision::Expire;
    }
    Decision::Wait
}

/// One rollout row.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Rollout {
    pub id: String,
    pub kind: String,
    pub cell: String,
    pub salt: [u8; 16],
    pub step: usize,
    pub weight_bp: u32,
    pub status: Status,
    pub step_started_ms: i64,
    pub fast_path: bool,
    pub incident_id: Option<String>,
    pub route_match: Vec<String>,
}

impl Rollout {
    /// The stateless green weight for the routes, in basis points.
    #[must_use]
    pub fn route_weight(&self) -> u32 {
        match self.status {
            Status::Active => self.weight_bp,
            Status::Held | Status::Aborted => 0,
            Status::Promoted => BUCKETS,
        }
    }

    /// The color of a new admission.
    #[must_use]
    pub fn color_for(&self, project_id: &str, tester: Tester) -> Color {
        match self.status {
            Status::Active => cohort::assign(
                &self.salt,
                project_id,
                tester,
                Some(STEPS[self.step].forced()),
                self.weight_bp,
            ),
            Status::Promoted => Color::Green,
            Status::Held | Status::Aborted => Color::Blue,
        }
    }
}

fn rollout_of(row: &EntityValue, route_match: Vec<String>) -> Option<Rollout> {
    Some(Rollout {
        id: text_of(row, "rolloutId")?,
        kind: text_of(row, "kind")?,
        cell: text_of(row, "cellId")?,
        salt: cohort::salt_of(&text_of(row, "salt")?)?,
        step: usize::try_from(int_of(row, "stepIndex")?).ok()?,
        weight_bp: u32::try_from(int_of(row, "weightBp")?).ok()?,
        status: Status::parse(&text_of(row, "statusId")?)?,
        step_started_ms: millis_of(row, "stepStartedDate")?,
        fast_path: text_of(row, "fastPath").as_deref() == Some("Y"),
        incident_id: text_of(row, "incidentId"),
        route_match,
    })
}

/// Read one rollout.
///
/// # Errors
///
/// A database error, or a row that does not parse.
pub fn load(facade: &EntityFacade, rollout_id: &str) -> Result<Option<Rollout>, Error> {
    let Some(row) = facade
        .find(ROLLOUT)?
        .eq("rolloutId", Value::string(rollout_id))
        .disable_authz()
        .one()?
    else {
        return Ok(None);
    };
    let green = target(facade, rollout_id, Color::Green)?;
    let route_match = green
        .as_ref()
        .and_then(|t| text_of(t, "routeMatch"))
        .map(|text| text.split('\n').map(str::to_owned).collect())
        .unwrap_or_default();
    rollout_of(&row, route_match)
        .map(Some)
        .ok_or_else(|| Error::new(format!("rollout {rollout_id} does not parse")))
}

fn target(facade: &EntityFacade, rollout_id: &str, color: Color) -> Result<Option<EntityValue>, Error> {
    facade
        .find(TARGET)?
        .eq("rolloutId", Value::string(rollout_id))
        .eq("color", Value::string(color.as_str()))
        .disable_authz()
        .one()
}

/// The start of a rollout.
#[derive(Debug, Clone)]
pub struct StartSpec<'a> {
    pub cell: &'a str,
    pub kind: Kind,
    pub started_by: &'a str,
    /// The pinned digest (an image digest list or an artifact version) of each color.
    pub blue: &'a str,
    pub green: &'a str,
    /// Path prefixes for a stateless route canary. Empty for runs only.
    pub route_match: &'a [String],
    pub health: CellHealth,
    pub in_window: bool,
    pub fast_path: Option<FastPath<'a>>,
}

fn active_rows(facade: &EntityFacade) -> Result<Vec<EntityValue>, Error> {
    Ok(facade
        .find(ROLLOUT)?
        .eq("statusId", Value::string(Status::Active.as_str()))
        .disable_authz()
        .list()?
        .iter()
        .cloned()
        .collect())
}

/// Start a rollout at step 1. Returns its ID, or the refusal.
///
/// # Errors
///
/// A database error, or no random bytes for the salt.
pub fn start(facade: &EntityFacade, spec: &StartSpec, now: i64) -> Result<Result<String, StartRefusal>, Error> {
    in_tx(facade, ROLLOUT, || {
        let active = active_rows(facade)?;
        if active
            .iter()
            .any(|r| text_of(r, "cellId").as_deref() == Some(spec.cell))
        {
            return Ok(Err(StartRefusal::CellBusy));
        }
        let other_fast = active.iter().any(|r| text_of(r, "fastPath").as_deref() == Some("Y"));
        if let Err(refusal) = waves::may_start(spec.health, spec.in_window, spec.fast_path, other_fast) {
            return Ok(Err(refusal));
        }
        let mut salt = [0u8; 16];
        getrandom::fill(&mut salt).map_err(|err| Error::new(format!("no random bytes for the rollout salt: {err}")))?;
        let mut row = facade.make_value(ROLLOUT)?;
        row.set_sequenced_id_primary(facade)?;
        let id = text_of(&row, "rolloutId").ok_or_else(|| Error::new("no rollout ID"))?;
        row.set("kind", Value::string(spec.kind.as_str()));
        row.set("cellId", Value::string(spec.cell));
        row.set("salt", Value::string(cohort::salt_hex(&salt)));
        row.set("keyKind", Value::string("projectId"));
        row.set("stepIndex", Value::I64(0));
        row.set("weightBp", Value::I64(i64::from(STEPS[0].weight_bp)));
        row.set("statusId", Value::string(Status::Active.as_str()));
        row.set("startedBy", Value::string(spec.started_by));
        row.set("startedDate", stamp(now));
        row.set("stepStartedDate", stamp(now));
        row.set(
            "fastPath",
            Value::string(if spec.fast_path.is_some() { "Y" } else { "N" }),
        );
        row.set("lastUpdated", stamp(now));
        row.create(facade)?;
        for (color, digest) in [(Color::Blue, spec.blue), (Color::Green, spec.green)] {
            let mut t = facade.make_value(TARGET)?;
            t.set("rolloutId", Value::string(&id));
            t.set("color", Value::string(color.as_str()));
            t.set("digest", Value::string(digest));
            t.set("routeMatch", Value::string(spec.route_match.join("\n")));
            t.create(facade)?;
        }
        Ok(Ok(id))
    })
}

/// The color and digest a run keeps from admission to end.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Pin {
    pub run_id: String,
    pub rollout_id: String,
    pub color: Color,
    pub digest: String,
}

fn pin_of(row: &EntityValue) -> Option<Pin> {
    Some(Pin {
        run_id: text_of(row, "runId")?,
        rollout_id: text_of(row, "rolloutId")?,
        color: Color::parse(&text_of(row, "color")?)?,
        digest: text_of(row, "digest")?,
    })
}

/// Admit a run: pin its color and digest. A retry or a restore of the same run gets the stored pin. `tester` comes
/// from server state.
///
/// # Errors
///
/// A database error, or an unknown rollout.
pub fn admit(
    facade: &EntityFacade,
    rollout_id: &str,
    run_id: &str,
    project_id: &str,
    tester: Tester,
    now: i64,
) -> Result<Pin, Error> {
    in_tx(facade, PIN, || {
        if let Some(row) = facade
            .find(PIN)?
            .eq("runId", Value::string(run_id))
            .disable_authz()
            .one()?
        {
            return pin_of(&row).ok_or_else(|| Error::new(format!("pin of {run_id} does not parse")));
        }
        let rollout = load(facade, rollout_id)?.ok_or_else(|| Error::new(format!("no rollout {rollout_id}")))?;
        let color = rollout.color_for(project_id, tester);
        let digest = target(facade, rollout_id, color)?
            .and_then(|t| text_of(&t, "digest"))
            .ok_or_else(|| Error::new(format!("rollout {rollout_id} has no {} target", color.as_str())))?;
        let mut row = facade.make_value(PIN)?;
        row.set("runId", Value::string(run_id));
        row.set("rolloutId", Value::string(rollout_id));
        row.set("color", Value::string(color.as_str()));
        row.set("digest", Value::string(&digest));
        row.set("stepIndex", Value::I64(i64::try_from(rollout.step).unwrap_or_default()));
        row.set("pinDate", stamp(now));
        row.create(facade)?;
        Ok(Pin {
            run_id: run_id.to_owned(),
            rollout_id: rollout_id.to_owned(),
            color,
            digest,
        })
    })
}

/// The outcome of one evaluation.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Next {
    Wait,
    Advanced(usize),
    Promoted,
    Held,
    /// The incident ID.
    Aborted(String),
    /// The rollout is not active; nothing changed.
    Settled(Status),
}

/// Evaluate the current step: record the checks, then apply the decision. `completed_runs` counts completed runs
/// of the step, once per admission ID.
///
/// # Errors
///
/// A database error, an unknown rollout or more than [`analysis::MAX_METRICS`] observations.
pub fn evaluate(
    facade: &EntityFacade,
    rollout_id: &str,
    now: i64,
    completed_runs: u64,
    green_s0: u64,
    observations: &[(analysis::Metric, Observation)],
) -> Result<Next, Error> {
    in_tx(facade, ROLLOUT, || {
        let rollout = load(facade, rollout_id)?.ok_or_else(|| Error::new(format!("no rollout {rollout_id}")))?;
        if rollout.status != Status::Active {
            return Ok(Next::Settled(rollout.status));
        }
        let (verdict, checks) = analysis::analyze(green_s0, observations).map_err(Error::new)?;
        for check in &checks {
            let mut row = facade.make_value(CHECK)?;
            row.set_sequenced_id_primary(facade)?;
            row.set("rolloutId", Value::string(rollout_id));
            row.set("stepIndex", Value::I64(i64::try_from(rollout.step).unwrap_or_default()));
            row.set("metric", Value::string(check.metric.as_str()));
            row.set("blueValue", Value::F64(check.blue));
            row.set("greenValue", Value::F64(check.green));
            row.set("outcome", Value::string(format!("{:?}", check.outcome).to_lowercase()));
            row.set("sample", Value::I64(i64::try_from(check.sample).unwrap_or(i64::MAX)));
            row.set("checkDate", stamp(now));
            row.create(facade)?;
        }
        let decision = decide(rollout.step, now - rollout.step_started_ms, completed_runs, &verdict);
        let mut row = facade
            .find(ROLLOUT)?
            .eq("rolloutId", Value::string(rollout_id))
            .for_update(true)
            .disable_authz()
            .one()?
            .ok_or_else(|| Error::new(format!("no rollout {rollout_id}")))?;
        let next = match decision {
            Decision::Wait => return Ok(Next::Wait),
            Decision::Advance => {
                let index = rollout.step + 1;
                row.set("stepIndex", Value::I64(i64::try_from(index).unwrap_or_default()));
                row.set("weightBp", Value::I64(i64::from(STEPS[index].weight_bp)));
                row.set("stepStartedDate", stamp(now));
                Next::Advanced(index)
            }
            Decision::Promote => {
                let index = STEPS.len() - 1;
                row.set("stepIndex", Value::I64(i64::try_from(index).unwrap_or_default()));
                row.set("weightBp", Value::I64(i64::from(BUCKETS)));
                row.set("stepStartedDate", stamp(now));
                row.set("statusId", Value::string(Status::Promoted.as_str()));
                Next::Promoted
            }
            Decision::Expire => {
                row.set("weightBp", Value::I64(0));
                row.set("statusId", Value::string(Status::Held.as_str()));
                Next::Held
            }
            Decision::Abort(_) => {
                let incident = ops::open_incident(
                    facade,
                    &IncidentFields {
                        severity: Severity::S2,
                        class: ErrorClass::RolloutAbort,
                        scope: ErrorScope::Cell,
                        evidence_hmac: "",
                        resource_ids: rollout_id,
                    },
                    now,
                )?;
                row.set("weightBp", Value::I64(0));
                row.set("statusId", Value::string(Status::Aborted.as_str()));
                row.set("incidentId", Value::string(&incident));
                Next::Aborted(incident)
            }
        };
        row.set("lastUpdated", stamp(now));
        row.update(facade)?;
        Ok(next)
    })
}
