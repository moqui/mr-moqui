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

//! Device hosts, installs, logs and recordings (plan 08 §6).
//!
//! - [`report_inventory`]: the enrolled host key signs the inventory. A revoked key or a pin mismatch refuses it.
//! - [`report_cleanup`]: a cleanup report is accepted only under a valid host signature, for that host's session.
//! - [`lose_host`]: host revocation ends every open session on the host and quarantines its slots.
//! - [`list_devices`]: configured and inventoried devices on the hosts a caller may use, with availability.
//! - [`check_install`]: the build receipt must match the session platform, the staged digest and the package.
//! - [`tail_logs`]: app-scoped lines, at most 32,000 characters from the end.
//! - [`start_recording`], [`stop_recording`], [`limit`] and [`interrupt_recordings`]: one recording per session,
//!   5 minutes and 100 MiB.

use moqui_core::entity::{EntityFacade, EntityValue};
use moqui_lib::error::Error;
use moqui_lib::object::Value;
use serde_json::{json, Value as Json};

use crate::device::{self, CleanupRefusal, CleanupReport, CommandRefusal, Platform, Status, HOST, SESSION, SLOT};
use crate::link::keys::{verify, SignedRequest};
use crate::link::{HostKind, Refusal};
use crate::support::{in_tx, int_of, json_of, millis_of, stamp, text_of};

pub(crate) const RECORDING: &str = "moqui.agent.code.AgentDeviceRecording";
pub(crate) const ARTIFACT: &str = "moqui.agent.AgentArtifact";

/// The path a host signs for an inventory report.
pub const INVENTORY_PATH: &str = "/device-hub/inventory";
/// The path a host signs for a cleanup report.
pub const CLEANUP_PATH: &str = "/device-hub/cleanup";
/// An inventory older than this marks the host offline: 5 minutes.
pub const INVENTORY_TTL_MS: i64 = 5 * 60_000;
/// The log tail cap: 32,000 characters.
pub const LOG_TAIL_MAX: usize = 32_000;
/// The recording time limit: 5 minutes.
pub const RECORDING_MAX_MS: i64 = 5 * 60_000;
/// The recording size limit: 100 MiB.
pub const RECORDING_MAX_BYTES: i64 = 100 * 1024 * 1024;

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum ReportRefusal {
    /// The signature, key, time, nonce or host check failed.
    Host(Refusal),
    /// The signed path is not the report path.
    Path,
    /// The host does not hold the `device` scope.
    Scope,
    /// The body is not the report shape.
    Body(&'static str),
    /// A pinned build value differs (Xcode, runtime, macOS or helper).
    Pin(String),
    /// The session belongs to another host.
    Session,
    Cleanup(CleanupRefusal),
}

fn verified(
    facade: &EntityFacade,
    req: &SignedRequest<'_>,
    path: &str,
    now: i64,
) -> Result<Result<(), ReportRefusal>, Error> {
    if req.kind != HostKind::DeviceHost || req.path != path {
        return Ok(Err(ReportRefusal::Path));
    }
    match verify(facade, req, now)? {
        Err(r) => Ok(Err(ReportRefusal::Host(r))),
        Ok(v) if !v.scopes.iter().any(|s| s == "device") => Ok(Err(ReportRefusal::Scope)),
        Ok(_) => Ok(Ok(())),
    }
}

/// Accept a signed inventory: `{"pins": {..}, "devices": [{"platform", "deviceRef", "name", "version"}]}`. Every pin
/// in the host's `settingsJson.pins` must match. Returns the device count.
///
/// # Errors
///
/// A database error.
pub fn report_inventory(
    facade: &EntityFacade,
    req: &SignedRequest<'_>,
    now: i64,
) -> Result<Result<usize, ReportRefusal>, Error> {
    if let Err(r) = verified(facade, req, INVENTORY_PATH, now)? {
        return Ok(Err(r));
    }
    let Ok(body) = serde_json::from_slice::<Json>(req.body) else {
        return Ok(Err(ReportRefusal::Body("json")));
    };
    let Some(devices) = body.get("devices").and_then(Json::as_array) else {
        return Ok(Err(ReportRefusal::Body("devices")));
    };
    for d in devices {
        let platform = d.get("platform").and_then(Json::as_str);
        if !matches!(platform, Some("ios" | "android"))
            || d.get("deviceRef").and_then(Json::as_str).is_none_or(str::is_empty)
        {
            return Ok(Err(ReportRefusal::Body("device")));
        }
    }
    in_tx(facade, HOST, || {
        let Some(mut host) = facade
            .find(HOST)?
            .eq("deviceHostId", Value::string(req.host_id))
            .for_update(true)
            .disable_authz()
            .one()?
        else {
            return Ok(Err(ReportRefusal::Host(Refusal::NotFound)));
        };
        if let Some(Json::Object(pins)) = json_of(&host, "settingsJson").get("pins") {
            for (name, want) in pins {
                if body.get("pins").and_then(|p| p.get(name)) != Some(want) {
                    return Ok(Err(ReportRefusal::Pin(name.clone())));
                }
            }
        }
        host.set("inventoryJson", Value::string(body.to_string()));
        host.set("inventoryDate", stamp(now));
        host.set("inventoryKeyId", Value::string(req.key_id));
        host.update(facade)?;
        Ok(Ok(devices.len()))
    })
}

/// Accept a signed cleanup report: `{"sessionId", "fence", "backendRef", "clean"}`. The session must be on the
/// signing host.
///
/// # Errors
///
/// A database error.
pub fn report_cleanup(
    facade: &EntityFacade,
    req: &SignedRequest<'_>,
    now: i64,
) -> Result<Result<Status, ReportRefusal>, Error> {
    if let Err(r) = verified(facade, req, CLEANUP_PATH, now)? {
        return Ok(Err(r));
    }
    let Ok(body) = serde_json::from_slice::<Json>(req.body) else {
        return Ok(Err(ReportRefusal::Body("json")));
    };
    let (Some(session_id), Some(fence), Some(backend_ref), Some(clean)) = (
        body.get("sessionId").and_then(Json::as_str),
        body.get("fence").and_then(Json::as_i64),
        body.get("backendRef").and_then(Json::as_str),
        body.get("clean").and_then(Json::as_bool),
    ) else {
        return Ok(Err(ReportRefusal::Body("report")));
    };
    let row = facade
        .find(SESSION)?
        .eq("deviceSessionId", Value::string(session_id))
        .disable_authz()
        .one()?;
    if row.and_then(|r| text_of(&r, "deviceHostId")).as_deref() != Some(req.host_id) {
        return Ok(Err(ReportRefusal::Session));
    }
    let report = CleanupReport {
        session_id: session_id.into(),
        fence,
        backend_ref: backend_ref.into(),
        clean,
    };
    Ok(device::cleanup(facade, &report, now)?.map_err(ReportRefusal::Cleanup))
}

/// Host loss or revocation: every open session on the host moves to `cleanup_failed` with a new fence, its recordings
/// stop as interrupted, and its slot is quarantined. Returns the session count. It joins the caller's transaction.
///
/// # Errors
///
/// A database error.
pub fn lose_host(facade: &EntityFacade, host_id: &str, now: i64) -> Result<usize, Error> {
    in_tx(facade, SESSION, || lose_host_in(facade, host_id, now))
}

fn lose_host_in(facade: &EntityFacade, host_id: &str, now: i64) -> Result<usize, Error> {
    let open: Vec<EntityValue> = facade
        .find(SESSION)?
        .eq("deviceHostId", Value::string(host_id))
        .condition(moqui_db::sql::Condition::is_null("closedDate"))
        .for_update(true)
        .disable_authz()
        .list()?
        .into_values();
    let count = open.len();
    for mut row in open {
        let id = text_of(&row, "deviceSessionId").unwrap_or_default();
        let slot = facade
            .find(SLOT)?
            .eq("deviceHostId", Value::string(host_id))
            .eq("platform", Value::string(text_of(&row, "platform").unwrap_or_default()))
            .eq(
                "deviceRef",
                Value::string(text_of(&row, "deviceRef").unwrap_or_default()),
            )
            .for_update(true)
            .disable_authz()
            .one()?;
        let fence = int_of(&row, "fenceToken")
            .unwrap_or(0)
            .max(slot.as_ref().and_then(|s| int_of(s, "fenceToken")).unwrap_or(0))
            + 1;
        row.set("statusId", Value::string(Status::CleanupFailed.as_str()));
        row.set("fenceToken", Value::I64(fence));
        row.set("leaseExpireDate", stamp(now));
        row.set("closedDate", stamp(now));
        row.update(facade)?;
        interrupt_recordings(facade, &id, now)?;
        if let Some(mut slot) = slot {
            slot.set("fenceToken", Value::I64(fence));
            slot.set("quarantined", Value::string("Y"));
            slot.set("lastChangeDate", stamp(now));
            slot.update(facade)?;
        }
    }
    Ok(count)
}

/// Whether a device is free, held, or on a host that does not report.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Availability {
    Free,
    Busy,
    Offline,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct DeviceEntry {
    pub host_id: String,
    pub platform: String,
    pub device_ref: String,
    pub name: String,
    pub version: String,
    pub availability: Availability,
}

/// List the devices on the `allowed` hosts. Revoked and disabled hosts and other hosts are absent. A host whose signed
/// inventory is older than 5 minutes is offline. A held or quarantined slot is busy.
///
/// # Errors
///
/// A database error.
pub fn list_devices(
    facade: &EntityFacade,
    allowed: &[&str],
    platform: Option<Platform>,
    now: i64,
) -> Result<Vec<DeviceEntry>, Error> {
    let mut out = Vec::new();
    for host_id in allowed {
        let Some(host) = facade
            .find(HOST)?
            .eq("deviceHostId", Value::string(*host_id))
            .disable_authz()
            .one()?
        else {
            continue;
        };
        if text_of(&host, "statusId").as_deref() == Some("revoked") || text_of(&host, "enabled").as_deref() == Some("N")
        {
            continue;
        }
        let fresh = millis_of(&host, "inventoryDate").is_some_and(|d| now - d <= INVENTORY_TTL_MS);
        let inventory = json_of(&host, "inventoryJson");
        for d in inventory.get("devices").and_then(Json::as_array).into_iter().flatten() {
            let field = |k: &str| d.get(k).and_then(Json::as_str).unwrap_or_default().to_string();
            let p = field("platform");
            if platform.is_some_and(|want| want.as_str() != p) {
                continue;
            }
            let device_ref = field("deviceRef");
            let held = facade
                .find(SLOT)?
                .eq("deviceHostId", Value::string(*host_id))
                .eq("platform", Value::string(&p))
                .eq("deviceRef", Value::string(&device_ref))
                .disable_authz()
                .one()?
                .is_some_and(|s| {
                    text_of(&s, "liveSessionId").is_some() || text_of(&s, "quarantined").as_deref() == Some("Y")
                });
            out.push(DeviceEntry {
                host_id: (*host_id).to_string(),
                platform: p,
                device_ref,
                name: field("name"),
                version: field("version"),
                availability: if !fresh {
                    Availability::Offline
                } else if held {
                    Availability::Busy
                } else {
                    Availability::Free
                },
            });
        }
    }
    Ok(out)
}

/// An install request after the bytes are staged.
#[derive(Debug, Clone)]
pub struct InstallInput<'a> {
    pub session_id: &'a str,
    pub fence: i64,
    pub user: &'a str,
    pub artifact_id: &'a str,
    /// The project of the caller's thread.
    pub project_id: &'a str,
    /// The package (Android) or bundle ID (iOS) the caller declares.
    pub package_id: &'a str,
    /// `sha256:<hex>` of the staged bytes.
    pub staged_digest: &'a str,
    /// The staged file name. Only a plain name is allowed.
    pub file_name: &'a str,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum InstallRefusal {
    Lease(CommandRefusal),
    NoArtifact,
    NoReceipt,
    UntrustedJob,
    Project,
    Platform,
    Digest,
    Package,
    Name,
}

/// The job kinds whose receipts may install: the permitted build job and the macOS build environment.
const TRUSTED_JOBS: [&str; 2] = ["android-build", "ios-simulator-build"];

/// Check an install before any host command: lease, then the artifact's build receipt against the session platform,
/// the caller's project, the declared package and the staged digest. Returns the digest to install.
///
/// # Errors
///
/// A database error.
pub fn check_install(
    facade: &EntityFacade,
    input: &InstallInput<'_>,
    now: i64,
) -> Result<Result<String, InstallRefusal>, Error> {
    if let Err(r) = device::check(facade, input.session_id, input.fence, input.user, now)? {
        return Ok(Err(InstallRefusal::Lease(r)));
    }
    let name = input.file_name;
    if name.is_empty() || name.contains(['/', '\\', ':']) || name == ".." || name.starts_with('.') {
        return Ok(Err(InstallRefusal::Name));
    }
    let platform = facade
        .find(SESSION)?
        .eq("deviceSessionId", Value::string(input.session_id))
        .disable_authz()
        .one()?
        .and_then(|r| text_of(&r, "platform"))
        .unwrap_or_default();
    let Some(artifact) = facade
        .find(ARTIFACT)?
        .eq("agentArtifactId", Value::string(input.artifact_id))
        .disable_authz()
        .one()?
    else {
        return Ok(Err(InstallRefusal::NoArtifact));
    };
    let receipt = json_of(&artifact, "buildReceiptJson");
    let field = |k: &str| receipt.get(k).and_then(Json::as_str).unwrap_or_default();
    if receipt.is_null() || field("digest").is_empty() {
        return Ok(Err(InstallRefusal::NoReceipt));
    }
    let checks = [
        (
            TRUSTED_JOBS.contains(&field("jobKind")) && !field("jobId").is_empty(),
            InstallRefusal::UntrustedJob,
        ),
        (field("projectId") == input.project_id, InstallRefusal::Project),
        (field("platform") == platform, InstallRefusal::Platform),
        (field("packageId") == input.package_id, InstallRefusal::Package),
        (field("digest") == input.staged_digest, InstallRefusal::Digest),
    ];
    if let Some((_, refusal)) = checks.into_iter().find(|(ok, _)| !ok) {
        return Ok(Err(refusal));
    }
    Ok(Ok(input.staged_digest.to_string()))
}

/// One log line with the app that wrote it.
#[derive(Debug, Clone)]
pub struct LogLine<'a> {
    pub app_id: &'a str,
    pub text: &'a str,
}

/// The lines of `app_id` only, joined with newlines, cut to the last `tail` characters (at most 32,000). Returns the
/// text and whether it was cut.
#[must_use]
pub fn tail_logs(lines: &[LogLine<'_>], app_id: &str, tail: usize) -> (String, bool) {
    let cap = tail.min(LOG_TAIL_MAX);
    let text = lines
        .iter()
        .filter(|l| l.app_id == app_id)
        .map(|l| l.text)
        .collect::<Vec<_>>()
        .join("\n");
    let count = text.chars().count();
    if count <= cap {
        return (text, false);
    }
    (text.chars().skip(count - cap).collect(), true)
}

/// A device recording as the caller sees it.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Recording {
    pub recording_id: String,
    pub status: String,
    pub reason: Option<String>,
    pub artifact_id: Option<String>,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum RecordingRefusal {
    Lease(CommandRefusal),
    /// Another recording runs on this session.
    Taken(String),
    NoRecording,
    NotOwner,
}

fn recording_of(row: &EntityValue) -> Recording {
    Recording {
        recording_id: text_of(row, "recordingId").unwrap_or_default(),
        status: text_of(row, "statusId").unwrap_or_default(),
        reason: text_of(row, "endReason"),
        artifact_id: text_of(row, "artifactId"),
    }
}

fn running(facade: &EntityFacade, session_id: &str) -> Result<Vec<EntityValue>, Error> {
    Ok(facade
        .find(RECORDING)?
        .eq("deviceSessionId", Value::string(session_id))
        .eq("statusId", Value::string("running"))
        .for_update(true)
        .disable_authz()
        .list()?
        .into_values())
}

/// Start a recording under the current lease. A replay of the request returns the running recording.
///
/// # Errors
///
/// A database error.
pub fn start_recording(
    facade: &EntityFacade,
    session_id: &str,
    fence: i64,
    user: &str,
    request_id: &str,
    now: i64,
) -> Result<Result<Recording, RecordingRefusal>, Error> {
    in_tx(facade, RECORDING, || {
        if let Err(r) = device::check(facade, session_id, fence, user, now)? {
            return Ok(Err(RecordingRefusal::Lease(r)));
        }
        if let Some(row) = running(facade, session_id)?.into_iter().next() {
            let same = text_of(&row, "ownerUserId").as_deref() == Some(user)
                && text_of(&row, "requestId").as_deref() == Some(request_id);
            return Ok(if same {
                Ok(recording_of(&row))
            } else {
                Err(RecordingRefusal::Taken(
                    text_of(&row, "recordingId").unwrap_or_default(),
                ))
            });
        }
        let mut row = facade.make_value(RECORDING)?;
        row.set_sequenced_id_primary(facade)?;
        row.set("deviceSessionId", Value::string(session_id));
        row.set("fenceToken", Value::I64(fence));
        row.set("ownerUserId", Value::string(user));
        row.set("requestId", Value::string(request_id));
        row.set("statusId", Value::string("running"));
        row.set("byteCount", Value::I64(0));
        row.set("startedDate", stamp(now));
        row.create(facade)?;
        Ok(Ok(recording_of(&row)))
    })
}

/// The limit a running recording reached, if any: `time` after 5 minutes, `size` past 100 MiB.
#[must_use]
pub fn limit(started: i64, now: i64, bytes: i64) -> Option<&'static str> {
    if now - started >= RECORDING_MAX_MS {
        Some("time")
    } else if bytes >= RECORDING_MAX_BYTES {
        Some("size")
    } else {
        None
    }
}

/// End a recording with its stored artifact. A limit ends it as `limited`. A repeat stop returns the same artifact.
///
/// # Errors
///
/// A database error.
pub fn stop_recording(
    facade: &EntityFacade,
    recording_id: &str,
    user: &str,
    artifact_id: &str,
    bytes: i64,
    now: i64,
) -> Result<Result<Recording, RecordingRefusal>, Error> {
    in_tx(facade, RECORDING, || {
        let Some(mut row) = facade
            .find(RECORDING)?
            .eq("recordingId", Value::string(recording_id))
            .for_update(true)
            .disable_authz()
            .one()?
        else {
            return Ok(Err(RecordingRefusal::NoRecording));
        };
        if text_of(&row, "ownerUserId").as_deref() != Some(user) {
            return Ok(Err(RecordingRefusal::NotOwner));
        }
        if text_of(&row, "statusId").as_deref() != Some("running") {
            return Ok(Ok(recording_of(&row)));
        }
        let reason = limit(millis_of(&row, "startedDate").unwrap_or(now), now, bytes);
        row.set(
            "statusId",
            Value::string(if reason.is_some() { "limited" } else { "succeeded" }),
        );
        row.set("endReason", Value::string(reason.unwrap_or("stop")));
        row.set("byteCount", Value::I64(bytes.min(RECORDING_MAX_BYTES)));
        row.set("artifactId", Value::string(artifact_id));
        row.set("endedDate", stamp(now));
        row.update(facade)?;
        Ok(Ok(recording_of(&row)))
    })
}

/// Close, expiry or host loss: running recordings of the session end as `interrupted`. Returns the count.
///
/// # Errors
///
/// A database error.
pub fn interrupt_recordings(facade: &EntityFacade, session_id: &str, now: i64) -> Result<usize, Error> {
    in_tx(facade, RECORDING, || {
        let rows = running(facade, session_id)?;
        let count = rows.len();
        for mut row in rows {
            row.set("statusId", Value::string("interrupted"));
            row.set("endReason", Value::string("closed"));
            row.set("endedDate", stamp(now));
            row.update(facade)?;
        }
        Ok(count)
    })
}

/// The JSON shape of a device entry for `device_list`.
#[must_use]
pub fn entry_json(e: &DeviceEntry) -> Json {
    json!({
        "hostId": e.host_id,
        "platform": e.platform,
        "deviceId": e.device_ref,
        "name": e.name,
        "version": e.version,
        "availability": match e.availability {
            Availability::Free => "available",
            Availability::Busy => "busy",
            Availability::Offline => "offline",
        },
    })
}
