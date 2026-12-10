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

//! Device leases and actions (plan 08 §6): one live lease per device slot, a fence on every command, and cleanup
//! before reuse.
//!
//! - [`open`]: claim the slot `(deviceHostId, platform, deviceRef)` in one transaction. The slot row is the claim
//!   lock and holds the last fence. A replay of the same request returns the same session.
//! - [`ready`]: the backend reports boot with its identity. Only then do commands run.
//! - [`check`]: every command gives the session and fence. A stale fence, an expired lease, another controller or a
//!   session that is not ready refuses the command.
//! - [`renew`]: live activity moves the lease end to now + 90 s.
//! - [`close`] and [`expire`]: revoke first. The fence advances and the session moves to `closing`. The slot stays
//!   held until a cleanup report arrives.
//! - [`cleanup`]: the report must carry the fence at close and the same backend identity. Success frees the slot.
//!   Failure quarantines it.
//! - [`admit_action`]: the platform map for `DeviceActionInput`. Refuse before any host command starts.
//!
//! Time is the server's clock in milliseconds, passed in.

use moqui_core::entity::{EntityFacade, EntityValue};
use moqui_lib::error::Error;
use moqui_lib::object::Value;

use crate::support::{in_tx, int_of, millis_of, stamp, text_of};

pub(crate) const HOST: &str = "moqui.agent.code.AgentDeviceHost";
pub(crate) const SESSION: &str = "moqui.agent.code.AgentDeviceSession";
pub(crate) const SLOT: &str = "moqui.agent.code.AgentDeviceSlot";

/// The lease length: 90 s.
pub const LEASE_MS: i64 = 90_000;
/// Live activity renews the lease when this much of it is used: 30 s.
pub const RENEW_AFTER_MS: i64 = 30_000;

/// A device platform.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Platform {
    Ios,
    Android,
}

impl Platform {
    #[must_use]
    pub const fn as_str(self) -> &'static str {
        match self {
            Self::Ios => "ios",
            Self::Android => "android",
        }
    }
}

/// The states on `AgentDeviceSession.statusId`.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Status {
    Opening,
    Ready,
    Closing,
    Closed,
    CleanupFailed,
}

impl Status {
    #[must_use]
    pub const fn as_str(self) -> &'static str {
        match self {
            Self::Opening => "opening",
            Self::Ready => "ready",
            Self::Closing => "closing",
            Self::Closed => "closed",
            Self::CleanupFailed => "cleanup_failed",
        }
    }

    #[must_use]
    pub fn parse(text: &str) -> Option<Self> {
        [
            Self::Opening,
            Self::Ready,
            Self::Closing,
            Self::Closed,
            Self::CleanupFailed,
        ]
        .into_iter()
        .find(|s| s.as_str() == text)
    }

    /// The lease still holds authority: opening or ready.
    #[must_use]
    pub const fn live(self) -> bool {
        matches!(self, Self::Opening | Self::Ready)
    }
}

/// A request to claim one device.
#[derive(Debug, Clone)]
pub struct OpenSpec {
    pub host_id: String,
    pub platform: Platform,
    pub device_ref: String,
    pub user_id: String,
    pub run_id: String,
    pub request_id: String,
}

/// A claimed lease as the caller sees it.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Lease {
    pub session_id: String,
    pub fence: i64,
    pub expires: i64,
    pub status: Status,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum OpenRefusal {
    /// No active enrolled host.
    Host,
    /// Another live lease holds the slot.
    Busy(String),
    /// The previous lease ended and its cleanup is not confirmed.
    CleanupPending(String),
    /// Cleanup failed or the host was lost. A person must release the slot.
    Quarantined,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum CommandRefusal {
    NoSession,
    StaleFence,
    Expired,
    NotReady,
    NotController,
}

fn lease_of(row: &EntityValue) -> Lease {
    Lease {
        session_id: text_of(row, "deviceSessionId").unwrap_or_default(),
        fence: int_of(row, "fenceToken").unwrap_or(0),
        expires: millis_of(row, "leaseExpireDate").unwrap_or(0),
        status: text_of(row, "statusId")
            .and_then(|s| Status::parse(&s))
            .unwrap_or(Status::Closed),
    }
}

fn session(facade: &EntityFacade, id: &str) -> Result<Option<EntityValue>, Error> {
    facade
        .find(SESSION)?
        .eq("deviceSessionId", Value::string(id))
        .for_update(true)
        .disable_authz()
        .one()
}

fn slot_of(facade: &EntityFacade, row: &EntityValue) -> Result<Option<EntityValue>, Error> {
    facade
        .find(SLOT)?
        .eq(
            "deviceHostId",
            Value::string(text_of(row, "deviceHostId").unwrap_or_default()),
        )
        .eq("platform", Value::string(text_of(row, "platform").unwrap_or_default()))
        .eq(
            "deviceRef",
            Value::string(text_of(row, "deviceRef").unwrap_or_default()),
        )
        .for_update(true)
        .disable_authz()
        .one()
}

/// Claim a device slot. One live lease per slot; a replay of the request returns the same lease.
pub fn open(facade: &EntityFacade, spec: &OpenSpec, now: i64) -> Result<Result<Lease, OpenRefusal>, Error> {
    in_tx(facade, SESSION, || {
        // Lock the host row first so two concurrent first-time opens of a missing AgentDeviceSlot serialize cleanly
        // on PostgreSQL instead of racing into a primary-key conflict (lock-then-insert).
        let host = facade
            .find(HOST)?
            .eq("deviceHostId", Value::string(&spec.host_id))
            .for_update(true)
            .disable_authz()
            .one()?;
        let active = host.as_ref().is_some_and(|h| {
            text_of(h, "statusId").as_deref() != Some("revoked") && text_of(h, "enabled").as_deref() != Some("N")
        });
        if !active {
            return Ok(Err(OpenRefusal::Host));
        }
        let mut slot = match facade
            .find(SLOT)?
            .eq("deviceHostId", Value::string(&spec.host_id))
            .eq("platform", Value::string(spec.platform.as_str()))
            .eq("deviceRef", Value::string(&spec.device_ref))
            .for_update(true)
            .disable_authz()
            .one()?
        {
            Some(row) => row,
            None => {
                let mut row = facade.make_value(SLOT)?;
                row.set("deviceHostId", Value::string(&spec.host_id));
                row.set("platform", Value::string(spec.platform.as_str()));
                row.set("deviceRef", Value::string(&spec.device_ref));
                row.set("fenceToken", Value::I64(0));
                row.set("lastChangeDate", stamp(now));
                row.create(facade)?;
                row
            }
        };
        if text_of(&slot, "quarantined").as_deref() == Some("Y") {
            return Ok(Err(OpenRefusal::Quarantined));
        }
        if let Some(live) = text_of(&slot, "liveSessionId") {
            let Some(row) = session(facade, &live)? else {
                return Ok(Err(OpenRefusal::Quarantined));
            };
            if text_of(&row, "requestId").as_deref() == Some(spec.request_id.as_str())
                && text_of(&row, "controlUserId").as_deref() == Some(spec.user_id.as_str())
            {
                return Ok(Ok(lease_of(&row)));
            }
            let lease = lease_of(&row);
            if lease.status.live() && lease.expires > now {
                return Ok(Err(OpenRefusal::Busy(live)));
            }
            if lease.status.live() {
                revoke(facade, row, &mut slot, now)?;
            }
            return Ok(Err(OpenRefusal::CleanupPending(live)));
        }
        let fence = int_of(&slot, "fenceToken").unwrap_or(0) + 1;
        let mut row = facade.make_value(SESSION)?;
        row.set_sequenced_id_primary(facade)?;
        let id = text_of(&row, "deviceSessionId").unwrap_or_default();
        row.set("deviceHostId", Value::string(&spec.host_id));
        row.set("platform", Value::string(spec.platform.as_str()));
        row.set("deviceRef", Value::string(&spec.device_ref));
        row.set("claimRunId", Value::string(&spec.run_id));
        row.set("controlUserId", Value::string(&spec.user_id));
        row.set("requestId", Value::string(&spec.request_id));
        row.set("statusId", Value::string(Status::Opening.as_str()));
        row.set("fenceToken", Value::I64(fence));
        row.set("leaseExpireDate", stamp(now + LEASE_MS));
        row.set("openedDate", stamp(now));
        row.create(facade)?;
        slot.set("liveSessionId", Value::string(&id));
        slot.set("fenceToken", Value::I64(fence));
        slot.set("lastChangeDate", stamp(now));
        slot.update(facade)?;
        Ok(Ok(lease_of(&row)))
    })
}

/// Advance the fence and move a live session to `closing`. The slot stays held for cleanup.
fn revoke(facade: &EntityFacade, mut row: EntityValue, slot: &mut EntityValue, now: i64) -> Result<Lease, Error> {
    let fence = int_of(slot, "fenceToken")
        .unwrap_or(0)
        .max(int_of(&row, "fenceToken").unwrap_or(0))
        + 1;
    row.set("statusId", Value::string(Status::Closing.as_str()));
    row.set("fenceToken", Value::I64(fence));
    row.set("leaseExpireDate", stamp(now));
    row.update(facade)?;
    crate::device_host::interrupt_recordings(facade, &text_of(&row, "deviceSessionId").unwrap_or_default(), now)?;
    slot.set("fenceToken", Value::I64(fence));
    slot.set("lastChangeDate", stamp(now));
    slot.update(facade)?;
    Ok(lease_of(&row))
}

fn checked(row: &EntityValue, fence: i64, user: &str, now: i64) -> Result<Lease, CommandRefusal> {
    let lease = lease_of(row);
    if lease.fence != fence {
        return Err(CommandRefusal::StaleFence);
    }
    if !lease.status.live() || lease.expires <= now {
        return Err(CommandRefusal::Expired);
    }
    if text_of(row, "controlUserId").as_deref() != Some(user) {
        return Err(CommandRefusal::NotController);
    }
    Ok(lease)
}

/// The backend reports a booted device with its identity (pod UID or simulator UDID).
pub fn ready(
    facade: &EntityFacade,
    session_id: &str,
    fence: i64,
    backend_ref: &str,
    now: i64,
) -> Result<Result<Lease, CommandRefusal>, Error> {
    in_tx(facade, SESSION, || {
        let Some(mut row) = session(facade, session_id)? else {
            return Ok(Err(CommandRefusal::NoSession));
        };
        let lease = lease_of(&row);
        if lease.fence != fence {
            return Ok(Err(CommandRefusal::StaleFence));
        }
        if !lease.status.live() || lease.expires <= now {
            return Ok(Err(CommandRefusal::Expired));
        }
        row.set("statusId", Value::string(Status::Ready.as_str()));
        row.set("backendRef", Value::string(backend_ref));
        row.update(facade)?;
        Ok(Ok(lease_of(&row)))
    })
}

/// Check one command against the current lease. The backend checks the fence again before it runs.
pub fn check(
    facade: &EntityFacade,
    session_id: &str,
    fence: i64,
    user: &str,
    now: i64,
) -> Result<Result<Lease, CommandRefusal>, Error> {
    let Some(row) = facade
        .find(SESSION)?
        .eq("deviceSessionId", Value::string(session_id))
        .disable_authz()
        .one()?
    else {
        return Ok(Err(CommandRefusal::NoSession));
    };
    Ok(checked(&row, fence, user, now).and_then(|lease| {
        if lease.status == Status::Ready {
            Ok(lease)
        } else {
            Err(CommandRefusal::NotReady)
        }
    }))
}

/// Renew on live authorized activity. Before 30 s of use the lease is unchanged.
pub fn renew(
    facade: &EntityFacade,
    session_id: &str,
    fence: i64,
    user: &str,
    now: i64,
) -> Result<Result<Lease, CommandRefusal>, Error> {
    in_tx(facade, SESSION, || {
        let Some(mut row) = session(facade, session_id)? else {
            return Ok(Err(CommandRefusal::NoSession));
        };
        let lease = match checked(&row, fence, user, now) {
            Ok(lease) => lease,
            Err(refusal) => return Ok(Err(refusal)),
        };
        if lease.expires - now > LEASE_MS - RENEW_AFTER_MS {
            return Ok(Ok(lease));
        }
        row.set("leaseExpireDate", stamp(now + LEASE_MS));
        row.update(facade)?;
        Ok(Ok(lease_of(&row)))
    })
}

/// Close by the controller. Revoke first; a retry returns the same closing or closed lease.
pub fn close(
    facade: &EntityFacade,
    session_id: &str,
    fence: i64,
    user: &str,
    now: i64,
) -> Result<Result<Lease, CommandRefusal>, Error> {
    in_tx(facade, SESSION, || {
        let Some(row) = session(facade, session_id)? else {
            return Ok(Err(CommandRefusal::NoSession));
        };
        if text_of(&row, "controlUserId").as_deref() != Some(user) {
            return Ok(Err(CommandRefusal::NotController));
        }
        let lease = lease_of(&row);
        if !lease.status.live() {
            return Ok(Ok(lease));
        }
        if lease.fence != fence {
            return Ok(Err(CommandRefusal::StaleFence));
        }
        let Some(mut slot) = slot_of(facade, &row)? else {
            return Ok(Err(CommandRefusal::NoSession));
        };
        Ok(Ok(revoke(facade, row, &mut slot, now)?))
    })
}

/// Revoke every live lease whose end has passed. Returns the session IDs moved to `closing`.
pub fn expire(facade: &EntityFacade, now: i64) -> Result<Vec<String>, Error> {
    in_tx(facade, SESSION, || {
        let rows: Vec<EntityValue> = facade
            .find(SESSION)?
            .for_update(true)
            .disable_authz()
            .list()?
            .iter()
            .cloned()
            .collect();
        let mut out = Vec::new();
        for row in rows {
            let lease = lease_of(&row);
            if lease.status.live() && lease.expires <= now {
                if let Some(mut slot) = slot_of(facade, &row)? {
                    revoke(facade, row, &mut slot, now)?;
                    out.push(lease.session_id);
                }
            }
        }
        Ok(out)
    })
}

/// A backend cleanup report.
#[derive(Debug, Clone)]
pub struct CleanupReport {
    pub session_id: String,
    /// The fence at close or expiry.
    pub fence: i64,
    pub backend_ref: String,
    /// Streams ended, state destroyed and termination confirmed.
    pub clean: bool,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum CleanupRefusal {
    NoSession,
    /// The session is still live. Revoke first.
    NotClosing,
    StaleFence,
    WrongBackend,
}

/// Accept a cleanup report. A clean report frees the slot; a failed one quarantines it.
pub fn cleanup(
    facade: &EntityFacade,
    report: &CleanupReport,
    now: i64,
) -> Result<Result<Status, CleanupRefusal>, Error> {
    in_tx(facade, SESSION, || {
        let Some(mut row) = session(facade, &report.session_id)? else {
            return Ok(Err(CleanupRefusal::NoSession));
        };
        let lease = lease_of(&row);
        match lease.status {
            Status::Closed | Status::CleanupFailed => return Ok(Ok(lease.status)),
            Status::Opening | Status::Ready => return Ok(Err(CleanupRefusal::NotClosing)),
            Status::Closing => {}
        }
        if lease.fence != report.fence {
            return Ok(Err(CleanupRefusal::StaleFence));
        }
        let backend = text_of(&row, "backendRef");
        if backend.is_some() && backend.as_deref() != Some(report.backend_ref.as_str()) {
            return Ok(Err(CleanupRefusal::WrongBackend));
        }
        let status = if report.clean {
            Status::Closed
        } else {
            Status::CleanupFailed
        };
        row.set("statusId", Value::string(status.as_str()));
        row.set("closedDate", stamp(now));
        row.update(facade)?;
        if let Some(mut slot) = slot_of(facade, &row)? {
            if text_of(&slot, "liveSessionId").as_deref() == Some(report.session_id.as_str()) {
                if report.clean {
                    slot.set("liveSessionId", Value::Null);
                } else {
                    slot.set("quarantined", Value::string("Y"));
                }
                slot.set("lastChangeDate", stamp(now));
                slot.update(facade)?;
            }
        }
        Ok(Ok(status))
    })
}

/// The `DeviceActionInput` cases from device.ts.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Action<'a> {
    SetAppearance,
    SetTextSize,
    SetLocation,
    ClearLocation,
    SetPermission,
    OpenUrl,
    LaunchApp,
    TerminateApp,
    SetLiquidGlass,
    SetColorFilter,
    SendPush,
    SetOrientation,
    SetToggle(&'a str),
    Shake,
}

const IOS_TOGGLES: &[&str] = &[
    "reduceMotion",
    "increaseContrast",
    "reduceTransparency",
    "showBorders",
    "voiceOver",
];
const ANDROID_TOGGLES: &[&str] = &["reduceMotion", "networkEnabled"];

/// Admit an action for a platform, or return `Err("unsupported")` before any host command.
pub fn admit_action(platform: Platform, action: Action<'_>) -> Result<(), &'static str> {
    use Action as A;
    let ok = match action {
        A::SetAppearance
        | A::SetTextSize
        | A::SetLocation
        | A::ClearLocation
        | A::SetPermission
        | A::OpenUrl
        | A::LaunchApp
        | A::TerminateApp => true,
        A::SetLiquidGlass | A::SetColorFilter | A::SendPush => platform == Platform::Ios,
        A::SetOrientation => platform == Platform::Android,
        A::SetToggle(name) => match platform {
            Platform::Ios => IOS_TOGGLES.contains(&name),
            Platform::Android => ANDROID_TOGGLES.contains(&name),
        },
        A::Shake => false,
    };
    if ok {
        Ok(())
    } else {
        Err("unsupported")
    }
}

/// Deep-link targets: refuse management and file schemes before dispatch.
#[must_use]
pub fn deep_link_allowed(url: &str, registered_schemes: &[&str]) -> bool {
    let Some((scheme, rest)) = url.split_once(':') else {
        return false;
    };
    let scheme = scheme.to_ascii_lowercase();
    !rest.is_empty()
        && !matches!(
            scheme.as_str(),
            "file" | "content" | "intent" | "javascript" | "data" | "prefs" | "app-settings"
        )
        && registered_schemes.iter().any(|s| s.eq_ignore_ascii_case(&scheme))
}
