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

//! Scheduled tasks (plan 08 §9, plan 07 §3.1).
//!
//! A task is an `AgentTrigger` row with `scheduleKind`. Saving a task starts no run. A due slot starts a run only
//! when a human signed the exact schedule, scope, budget and run-as identity ([`authorize`]), and the run-as user
//! still has rights in the project at that occurrence. [`claim_due`] locks the trigger, inserts one occurrence per
//! slot, enqueues its launch effect and moves the cursor on, all in one transaction.

use jiff::civil::Date;
use jiff::tz::TimeZone;
use jiff::Timestamp;
use moqui_core::entity::{EntityFacade, EntityValue};
use moqui_db::sql::Condition;
use moqui_lib::error::Error;
use moqui_lib::object::Value;
use serde_json::json;

use super::{lock_trigger, may_work_in, sha256_hex, Refusal, MAX_PENDING, MIN_INTERVAL_S, OCCURRENCE, TRIGGER};
use crate::delegate::grant::Principal;
use crate::effect::{self, EffectSpec};
use crate::support::{in_tx, int_of, json_of, json_text, millis_of, stamp, text_of};

/// The launch effect of one occurrence.
pub const LAUNCH: &str = "schedule.launch";
const TRIGGER_STATE: &str = "moqui.agent.AgentTriggerState";

/// Failures in a row that open the trigger breaker when the trigger sets no `failureLimit`.
pub const FAILURE_LIMIT: i64 = 3;
const RUN_MODES: [&str; 3] = ["approval-required", "auto-accept-edits", "full-access"];

/// When a task runs.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Schedule {
    Interval {
        seconds: i64,
    },
    /// A local time of day in `zone` on `weekdays` (1 = Monday … 7 = Sunday; empty = every day).
    FixedTime {
        hour: i8,
        minute: i8,
        weekdays: Vec<i8>,
        zone: String,
    },
    /// One run at a UTC instant. It stays due across downtime.
    Once {
        at_ms: i64,
    },
    /// Runs only from webhook deliveries.
    Webhook,
}

impl Schedule {
    #[must_use]
    pub fn kind(&self) -> &'static str {
        match self {
            Self::Interval { .. } => "interval",
            Self::FixedTime { .. } => "fixed_time",
            Self::Once { .. } => "once",
            Self::Webhook => "webhook",
        }
    }

    fn check(&self) -> Result<(), Refusal> {
        match self {
            Self::Interval { seconds } if *seconds < MIN_INTERVAL_S => Err(Refusal::IntervalTooShort),
            Self::FixedTime {
                hour,
                minute,
                weekdays,
                zone,
            } => {
                if !(0..24).contains(hour) || !(0..60).contains(minute) {
                    return Err(Refusal::Invalid("time is HH:MM"));
                }
                if weekdays.iter().any(|d| !(1..=7).contains(d)) {
                    return Err(Refusal::Invalid("weekdays are 1 to 7"));
                }
                TimeZone::get(zone)
                    .map(|_| ())
                    .map_err(|_| Refusal::Invalid("unknown time zone"))
            }
            _ => Ok(()),
        }
    }

    fn of(row: &EntityValue) -> Option<Self> {
        match text_of(row, "scheduleKind")?.as_str() {
            // a legacy sub-minute interval is read as stored
            "interval" => Some(Self::Interval {
                seconds: int_of(row, "intervalSeconds")?,
            }),
            "fixed_time" => {
                let time = text_of(row, "timeOfDay")?;
                let (h, m) = time.split_once(':')?;
                let weekdays = text_of(row, "weekdays")
                    .unwrap_or_default()
                    .split(',')
                    .filter_map(|d| d.trim().parse().ok())
                    .collect();
                Some(Self::FixedTime {
                    hour: h.parse().ok()?,
                    minute: m.parse().ok()?,
                    weekdays,
                    zone: text_of(row, "timeZone").unwrap_or_else(|| "UTC".into()),
                })
            }
            "once" => Some(Self::Once {
                at_ms: millis_of(row, "runAtDate")?,
            }),
            "webhook" => Some(Self::Webhook),
            _ => None,
        }
    }

    fn write(&self, row: &mut EntityValue) {
        row.set("scheduleKind", Value::string(self.kind()));
        for field in ["intervalSeconds", "timeOfDay", "weekdays", "timeZone", "runAtDate"] {
            row.set(field, Value::Null);
        }
        match self {
            Self::Interval { seconds } => row.set("intervalSeconds", Value::I64(*seconds)),
            Self::FixedTime {
                hour,
                minute,
                weekdays,
                zone,
            } => {
                row.set("timeOfDay", Value::string(format!("{hour:02}:{minute:02}")));
                let days: Vec<String> = weekdays.iter().map(ToString::to_string).collect();
                row.set("weekdays", Value::string(days.join(",")));
                row.set("timeZone", Value::string(zone));
            }
            Self::Once { at_ms } => row.set("runAtDate", stamp(*at_ms)),
            Self::Webhook => {}
        }
    }

    fn to_json(&self) -> serde_json::Value {
        match self {
            Self::Interval { seconds } => json!({"kind": "interval", "seconds": seconds}),
            Self::FixedTime {
                hour,
                minute,
                weekdays,
                zone,
            } => json!({
                "kind": "fixed_time", "time": format!("{hour:02}:{minute:02}"), "weekdays": weekdays, "zone": zone,
            }),
            Self::Once { at_ms } => json!({"kind": "once", "at": at_ms}),
            Self::Webhook => json!({"kind": "webhook"}),
        }
    }
}

/// The first due instant after `after_ms`, in UTC milliseconds. `None` for a webhook task or a finished one-time task.
///
/// A fixed time is a local time in the saved zone. A local time that a daylight-saving change repeats runs once, at
/// the earlier instant. A local time the change skips runs at the instant after the gap.
#[must_use]
pub fn next_due(schedule: &Schedule, after_ms: i64) -> Option<i64> {
    match schedule {
        Schedule::Interval { seconds } => Some(after_ms + seconds * 1000),
        Schedule::Once { at_ms } => (*at_ms > after_ms).then_some(*at_ms),
        Schedule::Webhook => None,
        Schedule::FixedTime {
            hour,
            minute,
            weekdays,
            zone,
        } => {
            let tz = TimeZone::get(zone).ok()?;
            let mut day: Date = Timestamp::from_millisecond(after_ms).ok()?.to_zoned_datetime(tz.clone()).date();
            for _ in 0..9 {
                let weekday = day.weekday().to_monday_one_offset();
                if weekdays.is_empty() || weekdays.contains(&weekday) {
                    let local = day.at(*hour, *minute, 0, 0);
                    let at = tz
                        .to_ambiguous_zoned_datetime(local)
                        .compatible()
                        .ok()?
                        .timestamp()
                        .as_millisecond();
                    if at > after_ms {
                        return Some(at);
                    }
                }
                day = day.tomorrow().ok()?;
            }
            None
        }
    }
}

/// A create or update. `None` keeps the stored value on update.
#[derive(Debug, Clone, Default)]
pub struct TaskSpec {
    pub project_id: Option<String>,
    pub prompt: Option<String>,
    pub schedule: Option<Schedule>,
    pub title: Option<String>,
    pub enabled: Option<bool>,
    pub conversation_id: Option<String>,
    pub bind_to_thread: Option<bool>,
    pub fresh_session: Option<bool>,
    pub runtime_mode: Option<String>,
    pub budget_micros: Option<i64>,
    pub max_runs_per_hour: Option<i64>,
}

fn owned(row: &EntityValue, user: &str) -> bool {
    text_of(row, "createdByUserId").as_deref() == Some(user)
}

/// Create (`trigger_id` `None`) or update a task. Saving starts no run. A change to the schedule, project, mode, budget
/// or run-as identity moves `scheduleRevision` on and clears the signed authority.
///
/// # Errors
///
/// A storage failure.
pub fn store(
    facade: &EntityFacade,
    user: &str,
    trigger_id: Option<&str>,
    client_request_id: &str,
    spec: &TaskSpec,
    now: i64,
) -> Result<Result<String, Refusal>, Error> {
    in_tx(facade, TRIGGER, || {
        if trigger_id.is_none() {
            let earlier = facade
                .find(TRIGGER)?
                .eq("clientRequestId", Value::string(client_request_id))
                .eq("createdByUserId", Value::string(user))
                .disable_authz()
                .one()?;
            if let Some(row) = earlier {
                return Ok(Ok(text_of(&row, "triggerId").unwrap_or_default()));
            }
        }
        let mut row = match trigger_id {
            Some(id) => {
                let Some(row) = lock_trigger(facade, id)? else {
                    return Ok(Err(Refusal::NotFound));
                };
                if !owned(&row, user) {
                    return Ok(Err(Refusal::NotOwner));
                }
                row
            }
            None => {
                if spec.project_id.is_none() || spec.prompt.is_none() || spec.schedule.is_none() {
                    return Ok(Err(Refusal::Invalid(
                        "a new task needs a project, a prompt and a schedule",
                    )));
                }
                let mut row = facade.make_value(TRIGGER)?;
                row.set_sequenced_id_primary(facade)?;
                row.set("createdByUserId", Value::string(user));
                row.set("runAsUserId", Value::string(user));
                row.set("triggerTypeEnumId", Value::string("AgttCodeTask"));
                row.set("scheduleRevision", Value::I64(0));
                row.set("clientRequestId", Value::string(client_request_id));
                row.set("paused", Value::string("N"));
                row
            }
        };
        if let Some(schedule) = &spec.schedule {
            if let Err(refusal) = schedule.check() {
                return Ok(Err(refusal));
            }
        }
        if let Some(project) = &spec.project_id {
            if !may_work_in(facade, user, project, now)? {
                return Ok(Err(Refusal::NoProject));
            }
        }
        if let Some(mode) = &spec.runtime_mode {
            if !RUN_MODES.contains(&mode.as_str()) {
                return Ok(Err(Refusal::Invalid("unknown runtime mode")));
            }
        }
        let before = authority(&row);
        if let Some(schedule) = &spec.schedule {
            schedule.write(&mut row);
        }
        let set_text = |row: &mut EntityValue, field: &str, value: &Option<String>| {
            if let Some(v) = value {
                row.set(field, Value::string(v));
            }
        };
        set_text(&mut row, "projectId", &spec.project_id);
        set_text(&mut row, "prompt", &spec.prompt);
        set_text(&mut row, "title", &spec.title);
        if let Some(mode) = &spec.runtime_mode {
            row.set("runtimeModeEnumId", Value::string(mode));
        }
        if let Some(budget) = spec.budget_micros {
            row.set("budgetMicros", Value::I64(budget));
        }
        if let Some(limit) = spec.max_runs_per_hour {
            row.set("maxRunsPerHour", Value::I64(limit.max(1)));
        }
        if let Some(enabled) = spec.enabled {
            row.set("paused", Value::string(if enabled { "N" } else { "Y" }));
        }
        if let Some(fresh) = spec.fresh_session {
            row.set("freshSession", Value::string(if fresh { "Y" } else { "N" }));
        }
        if let Some(thread) = &spec.conversation_id {
            row.set("conversationId", Value::string(thread));
        }
        // bind defaults true only for the user's own thread in the task's project
        let bind = match spec.bind_to_thread {
            Some(bind) => bind,
            None if trigger_id.is_none() => own_thread(facade, user, &row)?,
            None => text_of(&row, "bindToThread").as_deref() == Some("Y"),
        };
        if bind && !own_thread(facade, user, &row)? {
            return Ok(Err(Refusal::Invalid(
                "a bound task needs the user's own thread in its project",
            )));
        }
        row.set("bindToThread", Value::string(if bind { "Y" } else { "N" }));
        let after = authority(&row);
        if before != after {
            let revision = int_of(&row, "scheduleRevision").unwrap_or(0) + 1;
            row.set("scheduleRevision", Value::I64(revision));
            for field in [
                "authorityJson",
                "authorityHash",
                "authorityReceiptId",
                "authorizedByUserId",
                "authorizedDate",
            ] {
                row.set(field, Value::Null);
            }
            let schedule = Schedule::of(&row);
            let next = schedule
                .as_ref()
                .and_then(|s| next_due(s, now.max(created_floor(s, now))));
            row.set("nextRunDate", next.map_or(Value::Null, stamp));
        }
        if trigger_id.is_some() {
            row.update(facade)?;
        } else {
            row.create(facade)?;
        }
        Ok(Ok(text_of(&row, "triggerId").unwrap_or_default()))
    })
}

// a one-time task saved after its instant is due at once
const fn created_floor(schedule: &Schedule, now: i64) -> i64 {
    match schedule {
        Schedule::Once { at_ms } if *at_ms <= now => *at_ms - 1,
        _ => now,
    }
}

fn own_thread(facade: &EntityFacade, user: &str, row: &EntityValue) -> Result<bool, Error> {
    let Some(thread) = text_of(row, "conversationId") else {
        return Ok(false);
    };
    let found = facade
        .find(crate::shell::CONVERSATION)?
        .eq("conversationId", Value::string(&thread))
        .disable_authz()
        .one()?;
    Ok(found.is_some_and(|t| {
        text_of(&t, "userId").as_deref() == Some(user)
            && text_of(&t, "projectId") == text_of(row, "projectId")
            && text_of(&t, "statusId").as_deref() != Some("AgcDeleted")
    }))
}

/// The exact authority a human signs: schedule, scope, mode, budget, run-as identity and revision basis.
fn authority(row: &EntityValue) -> serde_json::Value {
    json!({
        "schedule": Schedule::of(row).map(|s| s.to_json()),
        "projectId": text_of(row, "projectId"),
        "conversationId": text_of(row, "conversationId"),
        "bindToThread": text_of(row, "bindToThread").as_deref() == Some("Y"),
        "runtimeMode": text_of(row, "runtimeModeEnumId").unwrap_or_else(|| "approval-required".into()),
        "budgetMicros": int_of(row, "budgetMicros"),
        "runAsUserId": text_of(row, "runAsUserId"),
    })
}

/// The authority to show the human and its hash, for the approval screen.
///
/// # Errors
///
/// A storage failure.
pub fn pending_authority(
    facade: &EntityFacade,
    trigger_id: &str,
) -> Result<Option<(serde_json::Value, String)>, Error> {
    let row = facade
        .find(TRIGGER)?
        .eq("triggerId", Value::string(trigger_id))
        .disable_authz()
        .one()?;
    Ok(row.map(|row| {
        let body = authority(&row);
        let hash = sha256_hex(json_text(&body).as_bytes());
        (body, hash)
    }))
}

/// Store the recurring authority. Only the run-as user, from the user interface, signs it, bound to the hash of the
/// exact authority now stored. An admin's run-as override is not accepted here.
///
/// # Errors
///
/// A storage failure.
pub fn authorize(
    facade: &EntityFacade,
    trigger_id: &str,
    hash: &str,
    receipt_id: &str,
    principal: &Principal,
    now: i64,
) -> Result<Result<(), Refusal>, Error> {
    in_tx(facade, TRIGGER, || {
        let Some(mut row) = lock_trigger(facade, trigger_id)? else {
            return Ok(Err(Refusal::NotFound));
        };
        let Principal::UserInterface { user_id } = principal else {
            return Ok(Err(Refusal::UserOnly));
        };
        if text_of(&row, "runAsUserId").as_deref() != Some(user_id.as_str()) {
            return Ok(Err(Refusal::UserOnly));
        }
        let body = authority(&row);
        let current = sha256_hex(json_text(&body).as_bytes());
        if current != hash {
            return Ok(Err(Refusal::AuthorityMismatch));
        }
        row.set("authorityJson", Value::string(json_text(&body)));
        row.set("authorityHash", Value::string(current));
        row.set("authorityReceiptId", Value::string(receipt_id));
        row.set("authorizedByUserId", Value::string(user_id));
        row.set("authorizedDate", stamp(now));
        row.update(facade)?;
        Ok(Ok(()))
    })
}

/// Pause or resume. Pause blocks new starts and keeps admitted runs. Resume computes the next slot from now; a
/// one-time task keeps its instant.
///
/// # Errors
///
/// A storage failure.
pub fn set_enabled(
    facade: &EntityFacade,
    user: &str,
    trigger_id: &str,
    enabled: bool,
    now: i64,
) -> Result<Result<(), Refusal>, Error> {
    in_tx(facade, TRIGGER, || {
        let Some(mut row) = lock_trigger(facade, trigger_id)? else {
            return Ok(Err(Refusal::NotFound));
        };
        if !owned(&row, user) {
            return Ok(Err(Refusal::NotOwner));
        }
        row.set("paused", Value::string(if enabled { "N" } else { "Y" }));
        if enabled {
            let schedule = Schedule::of(&row);
            let next = schedule.as_ref().and_then(|s| next_due(s, created_floor(s, now)));
            row.set("nextRunDate", next.map_or(Value::Null, stamp));
        }
        row.update(facade)?;
        Ok(Ok(()))
    })
}

/// Delete a task: queued occurrences become `skipped` (`deleted`), the hook route goes, and admitted runs continue.
///
/// # Errors
///
/// A storage failure.
pub fn delete(facade: &EntityFacade, user: &str, trigger_id: &str, now: i64) -> Result<Result<(), Refusal>, Error> {
    in_tx(facade, TRIGGER, || {
        let Some(row) = lock_trigger(facade, trigger_id)? else {
            return Ok(Err(Refusal::NotFound));
        };
        if !owned(&row, user) {
            return Ok(Err(Refusal::NotOwner));
        }
        for mut occ in occurrences(facade, trigger_id, Some("queued"))? {
            finish_row(&mut occ, "skipped", Some("deleted"), now);
            occ.update(facade)?;
        }
        if let Some(hook) = facade
            .find(super::HOOK)?
            .eq("triggerId", Value::string(trigger_id))
            .disable_authz()
            .one()?
        {
            hook.delete(facade)?;
        }
        facade
            .find(TRIGGER_STATE)?
            .eq("triggerId", Value::string(trigger_id))
            .disable_authz()
            .delete_all()?;
        row.delete(facade)?;
        Ok(Ok(()))
    })
}

fn occurrences(facade: &EntityFacade, trigger_id: &str, status: Option<&str>) -> Result<Vec<EntityValue>, Error> {
    let mut find = facade.find(OCCURRENCE)?.eq("triggerId", Value::string(trigger_id));
    if let Some(status) = status {
        find = find.eq("statusId", Value::string(status));
    }
    Ok(find.disable_authz().list()?.into_values())
}

fn finish_row(occ: &mut EntityValue, status: &str, reason: Option<&str>, now: i64) {
    occ.set("statusId", Value::string(status));
    if let Some(reason) = reason {
        occ.set("reason", Value::string(reason));
    }
    occ.set("finishedDate", stamp(now));
}

/// The owner's tasks, as T3's list shows them. No hook token or signature secret.
///
/// # Errors
///
/// A storage failure.
pub fn list(facade: &EntityFacade, user: &str, project_id: Option<&str>) -> Result<Vec<serde_json::Value>, Error> {
    let mut find = facade
        .find(TRIGGER)?
        .eq("createdByUserId", Value::string(user))
        .condition(Condition::is_not_null("scheduleKind"));
    if let Some(project) = project_id {
        find = find.eq("projectId", Value::string(project));
    }
    let mut out = Vec::new();
    for row in find.order_by("triggerId", false).disable_authz().list()?.into_values() {
        let id = text_of(&row, "triggerId").unwrap_or_default();
        let last = facade
            .find(OCCURRENCE)?
            .eq("triggerId", Value::string(&id))
            .order_by("createdDate", true)
            .limit(1)
            .disable_authz()
            .one()?;
        let hook = facade
            .find(super::HOOK)?
            .eq("triggerId", Value::string(&id))
            .disable_authz()
            .one()?;
        let current = sha256_hex(json_text(&authority(&row)).as_bytes());
        out.push(json!({
            "scheduledTaskId": id,
            "title": text_of(&row, "title"),
            "projectId": text_of(&row, "projectId"),
            "schedule": Schedule::of(&row).map(|s| s.to_json()),
            "timeZone": text_of(&row, "timeZone"),
            "enabled": text_of(&row, "paused").as_deref() != Some("Y"),
            "bindToThread": text_of(&row, "bindToThread").as_deref() == Some("Y"),
            "nextRunAt": millis_of(&row, "nextRunDate"),
            "authorized": text_of(&row, "authorityHash").as_deref() == Some(current.as_str()),
            "lastOutcome": last.as_ref().and_then(|o| text_of(o, "statusId")),
            "hook": hook.as_ref().map(|h| json!({"hookId": text_of(h, "hookId")})),
        }));
    }
    Ok(out)
}

/// One claimed occurrence.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Claimed {
    pub trigger_id: String,
    pub slot_key: String,
    /// `queued` when its launch effect is enqueued, else `skipped`.
    pub status: String,
    pub reason: Option<String>,
}

/// Claim every due slot. Each trigger is locked; update, pause, delete and claims share that lock.
///
/// # Errors
///
/// A storage failure.
pub fn claim_due(facade: &EntityFacade, now: i64) -> Result<Vec<Claimed>, Error> {
    let due = facade
        .find(TRIGGER)?
        .condition(Condition::is_in(
            "scheduleKind",
            vec![
                Value::string("interval"),
                Value::string("fixed_time"),
                Value::string("once"),
            ],
        ))
        .condition(Condition::less_equal("nextRunDate", stamp(now)))
        .disable_authz()
        .list()?
        .into_values();
    let mut out = Vec::new();
    for row in due {
        let id = text_of(&row, "triggerId").unwrap_or_default();
        if let Some(claimed) = claim_one(facade, &id, now)? {
            out.push(claimed);
        }
    }
    Ok(out)
}

fn claim_one(facade: &EntityFacade, trigger_id: &str, now: i64) -> Result<Option<Claimed>, Error> {
    in_tx(facade, TRIGGER, || {
        let Some(mut row) = lock_trigger(facade, trigger_id)? else {
            return Ok(None);
        };
        let Some(slot) = millis_of(&row, "nextRunDate").filter(|at| *at <= now) else {
            return Ok(None);
        };
        if text_of(&row, "paused").as_deref() == Some("Y") {
            return Ok(None);
        }
        let Some(schedule) = Schedule::of(&row) else {
            return Ok(None);
        };
        let slot_key = slot.to_string();
        // move the cursor past now: missed slots during downtime collapse into this one
        let mut next = next_due(&schedule, slot);
        while let Some(at) = next.filter(|at| *at <= now) {
            next = next_due(&schedule, at);
        }
        row.set("nextRunDate", next.map_or(Value::Null, stamp));
        row.update(facade)?;
        let claimed = admit(facade, &row, &slot_key, slot, None, now)?;
        Ok(Some(claimed))
    })
}

/// The check every start passes: the occurrence row is unique, then breaker, signed authority, current rights, rate
/// and pending caps. `prompt` overrides the stored prompt (a rendered webhook prompt).
pub(crate) fn admit(
    facade: &EntityFacade,
    trigger: &EntityValue,
    slot_key: &str,
    scheduled: i64,
    prompt: Option<&str>,
    now: i64,
) -> Result<Claimed, Error> {
    let trigger_id = text_of(trigger, "triggerId").unwrap_or_default();
    if let Some(found) = facade
        .find(OCCURRENCE)?
        .eq("triggerId", Value::string(&trigger_id))
        .eq("slotKey", Value::string(slot_key))
        .disable_authz()
        .one()?
    {
        return Ok(Claimed {
            trigger_id,
            slot_key: slot_key.into(),
            status: text_of(&found, "statusId").unwrap_or_default(),
            reason: text_of(&found, "reason"),
        });
    }
    let manual = slot_key.starts_with("manual:");
    let run_as = text_of(trigger, "runAsUserId").unwrap_or_default();
    let project = text_of(trigger, "projectId").unwrap_or_default();
    let signed =
        text_of(trigger, "authorityHash").is_some_and(|h| h == sha256_hex(json_text(&authority(trigger)).as_bytes()));
    let pending = occurrences(facade, &trigger_id, Some("queued"))?.len();
    let hour = facade
        .find(OCCURRENCE)?
        .eq("triggerId", Value::string(&trigger_id))
        .condition(Condition::greater("createdDate", stamp(now - 3_600_000)))
        .condition(Condition::not_equals("statusId", Value::string("skipped")))
        .disable_authz()
        .count()?;
    let limit = int_of(trigger, "maxRunsPerHour").unwrap_or(60);
    let state = facade
        .find(TRIGGER_STATE)?
        .eq("triggerId", Value::string(&trigger_id))
        .disable_authz()
        .one()?;
    let reason = if state
        .as_ref()
        .and_then(|row| text_of(row, "breakerStateCode"))
        .as_deref()
        == Some("open")
    {
        Some("breaker")
    } else if !manual && !signed {
        Some("unsigned")
    } else if !may_work_in(facade, &run_as, &project, now)? {
        Some("denied")
    } else if pending >= MAX_PENDING {
        Some("pending_cap")
    } else if hour >= limit {
        Some("rate")
    } else {
        None
    };
    let mut occ = facade.make_value(OCCURRENCE)?;
    occ.set("triggerId", Value::string(&trigger_id));
    occ.set("slotKey", Value::string(slot_key));
    occ.set("scheduledDate", stamp(scheduled));
    occ.set(
        "scheduleRevision",
        Value::I64(int_of(trigger, "scheduleRevision").unwrap_or(0)),
    );
    occ.set("runAsUserId", Value::string(&run_as));
    occ.set("createdDate", stamp(now));
    if let Some(reason) = reason {
        finish_row(&mut occ, "skipped", Some(reason), now);
        occ.create(facade)?;
        return Ok(Claimed {
            trigger_id,
            slot_key: slot_key.into(),
            status: "skipped".into(),
            reason: Some(reason.into()),
        });
    }
    // the run grant: the stored scope, bounded to this run; rights were rechecked above
    let scope = authority(trigger);
    let grant = json!({
        "projectId": project,
        "runtimeMode": scope["runtimeMode"],
        "budgetMicros": scope["budgetMicros"],
        "runAsUserId": run_as,
        "occurrence": format!("{trigger_id}:{slot_key}"),
        "expires": "run",
    });
    occ.set("statusId", Value::string("queued"));
    occ.set("grantJson", Value::string(json_text(&grant)));
    occ.create(facade)?;
    let stored = text_of(trigger, "prompt").unwrap_or_default();
    effect::enqueue(
        facade,
        &EffectSpec {
            effect_type: LAUNCH.into(),
            conversation_id: text_of(trigger, "conversationId"),
            payload: json!({
                "triggerId": trigger_id,
                "slotKey": slot_key,
                "prompt": prompt.unwrap_or(&stored),
            }),
        },
    )?;
    Ok(Claimed {
        trigger_id,
        slot_key: slot_key.into(),
        status: "queued".into(),
        reason: None,
    })
}

/// Run a task once now, under its project and mode ceiling. The schedule stays as it is. A webhook task refuses.
///
/// # Errors
///
/// A storage failure.
pub fn run_now(
    facade: &EntityFacade,
    user: &str,
    trigger_id: &str,
    request_id: &str,
    now: i64,
) -> Result<Result<Claimed, Refusal>, Error> {
    in_tx(facade, TRIGGER, || {
        let Some(row) = lock_trigger(facade, trigger_id)? else {
            return Ok(Err(Refusal::NotFound));
        };
        if !owned(&row, user) {
            return Ok(Err(Refusal::NotOwner));
        }
        if text_of(&row, "scheduleKind").as_deref() == Some("webhook") {
            return Ok(Err(Refusal::WebhookManual));
        }
        Ok(Ok(admit(
            facade,
            &row,
            &format!("manual:{request_id}"),
            now,
            None,
            now,
        )?))
    })
}

/// What happened to an occurrence's run.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Outcome {
    Running { run_id: String },
    Succeeded,
    Failed { reason: String },
    Skipped { reason: String },
}

/// Settle an occurrence. A terminal state is final. A failure counts once toward the trigger breaker; a success
/// resets it.
///
/// # Errors
///
/// A storage failure.
pub fn settle(
    facade: &EntityFacade,
    trigger_id: &str,
    slot_key: &str,
    outcome: &Outcome,
    now: i64,
) -> Result<bool, Error> {
    in_tx(facade, TRIGGER, || {
        let trigger = lock_trigger(facade, trigger_id)?;
        let Some(mut occ) = facade
            .find(OCCURRENCE)?
            .eq("triggerId", Value::string(trigger_id))
            .eq("slotKey", Value::string(slot_key))
            .for_update(true)
            .disable_authz()
            .one()?
        else {
            return Ok(false);
        };
        let state = text_of(&occ, "statusId").unwrap_or_default();
        if !matches!(state.as_str(), "queued" | "running") {
            return Ok(false);
        }
        match outcome {
            Outcome::Running { run_id } => {
                occ.set("statusId", Value::string("running"));
                occ.set("runId", Value::string(run_id));
            }
            Outcome::Succeeded => finish_row(&mut occ, "succeeded", None, now),
            Outcome::Failed { reason } => finish_row(&mut occ, "failed", Some(reason), now),
            Outcome::Skipped { reason } => finish_row(&mut occ, "skipped", Some(reason), now),
        }
        occ.update(facade)?;
        if let Some(mut trigger) = trigger {
            let mut state = match facade
                .find(TRIGGER_STATE)?
                .eq("triggerId", Value::string(trigger_id))
                .for_update(true)
                .disable_authz()
                .one()?
            {
                Some(state) => state,
                None => {
                    let mut state = facade.make_value(TRIGGER_STATE)?;
                    state.set("triggerId", Value::string(trigger_id));
                    state
                }
            };
            let failures = int_of(&state, "failureCount").unwrap_or(0);
            match outcome {
                Outcome::Failed { .. } => {
                    let failures = failures + 1;
                    state.set("failureCount", Value::I64(failures));
                    if failures >= int_of(&trigger, "failureLimit").unwrap_or(FAILURE_LIMIT) {
                        state.set("breakerStateCode", Value::string("open"));
                        state.set("breakerOpenedDate", stamp(now));
                    }
                }
                Outcome::Succeeded => state.set("failureCount", Value::I64(0)),
                _ => {}
            }
            if matches!(outcome, Outcome::Succeeded | Outcome::Failed { .. }) {
                state.create_or_update(facade)?;
            }
            if !matches!(outcome, Outcome::Running { .. }) {
                trigger.set(
                    "lastRunStatusEnumId",
                    Value::string(text_of(&occ, "statusId").unwrap_or_default()),
                );
            }
            trigger.update(facade)?;
        }
        Ok(true)
    })
}

/// Recovery after member loss: a queued occurrence whose launch effect is gone gets it again, under the same key.
///
/// # Errors
///
/// A storage failure.
pub fn reconcile(facade: &EntityFacade, trigger_id: &str) -> Result<usize, Error> {
    in_tx(facade, TRIGGER, || {
        let Some(trigger) = lock_trigger(facade, trigger_id)? else {
            return Ok(0);
        };
        let effects = facade
            .find(crate::effect::EFFECT)?
            .eq("effectType", Value::string(LAUNCH))
            .disable_authz()
            .list()?
            .into_values();
        let mut redone = 0;
        for occ in occurrences(facade, trigger_id, Some("queued"))? {
            let slot = text_of(&occ, "slotKey").unwrap_or_default();
            let live = effects.iter().any(|e| {
                let p = json_of(e, "payloadJson");
                p["triggerId"] == trigger_id && p["slotKey"] == slot.as_str()
            });
            if !live {
                effect::enqueue(
                    facade,
                    &EffectSpec {
                        effect_type: LAUNCH.into(),
                        conversation_id: text_of(&trigger, "conversationId"),
                        payload: json!({
                            "triggerId": trigger_id,
                            "slotKey": slot,
                            "prompt": text_of(&trigger, "prompt").unwrap_or_default(),
                        }),
                    },
                )?;
                redone += 1;
            }
        }
        Ok(redone)
    })
}

/// The command keys a launch uses: a retried effect finds the same thread and message.
#[must_use]
pub fn launch_keys(trigger_id: &str, slot_key: &str) -> (String, String) {
    let h = sha256_hex(format!("{trigger_id}:{slot_key}").as_bytes());
    (format!("so-{}", &h[..32]), format!("sm-{}", &h[..32]))
}

/// The `schedule.launch` effect: start the occurrence's run through normal command admission, under the run-as user.
/// A deleted task, a settled occurrence or lost rights start nothing.
fn launch(facade: &EntityFacade, effect: &crate::effect::Effect) -> Result<(), Error> {
    let trigger_id = effect.payload["triggerId"].as_str().unwrap_or_default().to_string();
    let slot_key = effect.payload["slotKey"].as_str().unwrap_or_default().to_string();
    let prompt = effect.payload["prompt"].as_str().unwrap_or_default().to_string();
    let now = crate::support::now_millis();
    let occ = facade
        .find(OCCURRENCE)?
        .eq("triggerId", Value::string(&trigger_id))
        .eq("slotKey", Value::string(&slot_key))
        .disable_authz()
        .one()?;
    if occ.as_ref().and_then(|o| text_of(o, "statusId")).as_deref() != Some("queued") {
        return Ok(());
    }
    let skip = |reason: &str| {
        settle(
            facade,
            &trigger_id,
            &slot_key,
            &Outcome::Skipped { reason: reason.into() },
            now,
        )
        .map(|_| ())
    };
    let Some(trigger) = facade
        .find(TRIGGER)?
        .eq("triggerId", Value::string(&trigger_id))
        .disable_authz()
        .one()?
    else {
        return skip("deleted");
    };
    let run_as = text_of(&trigger, "runAsUserId").unwrap_or_default();
    let project = text_of(&trigger, "projectId").unwrap_or_default();
    if !may_work_in(facade, &run_as, &project, now)? {
        return skip("denied");
    }
    let (thread_key, message_key) = launch_keys(&trigger_id, &slot_key);
    let bound = text_of(&trigger, "bindToThread").as_deref() == Some("Y");
    let thread_id = match text_of(&trigger, "conversationId").filter(|_| bound) {
        Some(thread) => thread,
        None => {
            let create = json!({
                "type": "thread.create",
                "commandId": thread_key,
                "threadId": thread_key,
                "projectId": project,
                "title": text_of(&trigger, "title"),
                "runtimeMode": text_of(&trigger, "runtimeModeEnumId").unwrap_or_else(|| "approval-required".into()),
            });
            if let Err(err) = crate::command::dispatch(facade, &run_as, &create, false) {
                return settle(
                    facade,
                    &trigger_id,
                    &slot_key,
                    &Outcome::Failed {
                        reason: err.code.into(),
                    },
                    now,
                )
                .map(|_| ());
            }
            thread_key
        }
    };
    let message = json!({
        "type": "message.dispatch",
        "commandId": message_key,
        "threadId": thread_id,
        "text": prompt,
        "dispatchMode": "queue",
    });
    let outcome = match crate::command::dispatch(facade, &run_as, &message, false) {
        Ok(receipt) => Outcome::Running {
            run_id: receipt.result["runId"].as_str().unwrap_or(&message_key).to_string(),
        },
        Err(err) => Outcome::Failed {
            reason: err.code.into(),
        },
    };
    settle(facade, &trigger_id, &slot_key, &outcome, now).map(|_| ())
}

inventory::submit! { crate::effect::EffectHandler { effect_type: LAUNCH, run: launch } }
