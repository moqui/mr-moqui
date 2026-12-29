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

//! Whether this server's clock is sure (plans/archive/Chat-Mesh.md §4.2, CM15): a node with no internet has no NTP, and
//! a mesh radio's clock is set from the server's at connect and never goes back, so a clock that is not synchronized
//! must not set it. The host reads what the system's time service says ([`set_source`]: on Linux systemd-timesyncd's
//! `/run/systemd/timesync/synchronized`, else `timedatectl show -p NTPSynchronized --value`, which answers for chrony and
//! ntpd too), and [`of_reading`] turns that into a [`ClockSync`]; elsewhere, or with neither, it is
//! [`ClockSync::Unknown`], which sets the radio's clock as before. A test, or an embedding with a clock of its own, sets
//! the state of one factory ([`set_for_factory`]).
//!
//! `org.moqui.chat.MeshClockServices`: `get#ClockState` (the Mesh section's note), `check#ClockReadiness` (the
//! readiness provider `chat.meshClock`, a warning while radios are attached and the clock is not synchronized) and
//! `store#RadioClock` (an administrator's "set the radio's clock anyway", `MeshRadio.clockAnyway`, audited).

use std::collections::BTreeMap;
use std::sync::{OnceLock, RwLock};

use moqui_lib::error::Error as LibError;
use moqui_lib::object::Value;

use super::chat_bridge::{param, text_of};
use crate::context::{ExecutionContext, ExecutionContextFactory};
use crate::entity::EntityFacade;

/// What the system's time service says: systemd-timesyncd's mark of a synchronized clock (`timesyncd`), and
/// `timedatectl`'s answer for `NTPSynchronized` (`timedatectl`: none when it was not asked, is missing or gave
/// nothing in time).
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Reading {
    pub timesyncd: bool,
    pub timedatectl: Option<String>,
}

/// Whether this server's clock is sure.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum ClockSync {
    /// Kept by NTP or another discipline.
    Synced,
    /// Not synchronized: no NTP since the start, or lost.
    Unsynced,
    /// This platform, or its time service, does not say.
    Unknown,
}

impl ClockSync {
    /// The clock is known not to be synchronized: a radio's clock is not set from it.
    #[must_use]
    pub fn unsure(self) -> bool {
        self == ClockSync::Unsynced
    }

    /// `synced`, `unsynced` or `unknown`.
    #[must_use]
    pub fn as_str(self) -> &'static str {
        match self {
            ClockSync::Synced => "synced",
            ClockSync::Unsynced => "unsynced",
            ClockSync::Unknown => "unknown",
        }
    }
}

/// The clock's state from a [`Reading`] (none: the platform gave none): synced when timesyncd marked it, else as
/// `timedatectl` answered (`yes` synced, `no` unsynced); anything else, or nothing, unknown.
#[must_use]
pub fn of_reading(reading: Option<&Reading>) -> ClockSync {
    let Some(reading) = reading else {
        return ClockSync::Unknown;
    };
    if reading.timesyncd {
        return ClockSync::Synced;
    }
    match reading.timedatectl.as_deref().map(str::trim) {
        Some("yes") => ClockSync::Synced,
        Some("no") => ClockSync::Unsynced,
        _ => ClockSync::Unknown,
    }
}

/// How the host reads the kernel's clock.
pub type Source = fn() -> Option<Reading>;

static SOURCE: OnceLock<Source> = OnceLock::new();

/// The host's reading of the kernel's clock, set once at its start (later calls change nothing).
pub fn set_source(source: Source) {
    let _ = SOURCE.set(source);
}

/// A factory's own clock state, in place of the host's reading.
#[derive(Default)]
struct Override(RwLock<Option<ClockSync>>);

/// The clock state of `factory` from now on (none: the host's reading again): a test's fake, or an embedding's.
pub fn set_for_factory(factory: &ExecutionContextFactory, state: Option<ClockSync>) {
    let held = factory.extension(|_| Override::default());
    *moqui_lib::sync::write(&held.0) = state;
}

/// The clock state of `factory`'s server now.
#[must_use]
pub fn current(factory: &ExecutionContextFactory) -> ClockSync {
    if let Some(state) = factory
        .extension_if_present::<Override>()
        .and_then(|held| *moqui_lib::sync::read(&held.0))
    {
        return state;
    }
    of_reading(SOURCE.get().and_then(|read| read()).as_ref())
}

/// Whether a radio's clock is set from this server's (plans/archive/Chat-Mesh.md §4.2): not from a clock known to be
/// unsure, unless an administrator turned on "set the radio's clock anyway" for that radio (`anyway`).
#[must_use]
pub fn radio_clock_allowed(state: ClockSync, anyway: bool) -> bool {
    !state.unsure() || anyway
}

/// What the Mesh section and the readiness say of the clock.
#[must_use]
pub fn clock_text(state: ClockSync) -> &'static str {
    match state {
        ClockSync::Synced => "This server's clock is synchronized",
        ClockSync::Unsynced => {
            "This server's clock is not synchronized (no NTP since it started): its radios' clocks are not set from it \
            unless set anyway"
        }
        ClockSync::Unknown => "This server cannot tell whether its clock is synchronized",
    }
}

pub(in crate::service) fn register(
    map: &mut BTreeMap<&'static str, crate::service::rust_services::RustServiceFn>,
) -> Result<(), String> {
    crate::rust_service!(map, get_clock_state)?;
    crate::rust_service!(map, check_clock_readiness)?;
    crate::rust_service!(map, store_radio_clock)?;
    Ok(())
}

const RADIO: &str = "moqui.chat.MeshRadio";
const BRIDGE: &str = "moqui.chat.ChatBridge";
const PROVIDER: &str = "chat.meshClock";

type Out = Result<BTreeMap<String, Value>, LibError>;

fn permitted(permission: &str) -> bool {
    crate::user::has_permission(permission).unwrap_or(false)
}

fn localized(text: &str) -> String {
    crate::l10n::localize(text).unwrap_or_else(|_| text.to_string())
}

/// Add the error `text` in the user's language, said before the messages are borrowed: looking a text up reads them.
fn refuse(text: &str) {
    let refusal = localized(text);
    ExecutionContext::with_current(|ec| ec.message().add_error(refusal));
}

fn state_now() -> ClockSync {
    ExecutionContext::with_current(|ec| current(ec.factory())).unwrap_or(ClockSync::Unknown)
}

/// `get#ClockState` (a bridge administrator, or `ADMIN_CONNECTION_VIEW`): `clockState` (synced, unsynced or unknown),
/// `unsure` and `clockText`; nothing for anyone else.
fn get_clock_state(_parameters: &BTreeMap<String, Value>, _facade: &EntityFacade) -> Out {
    let mut out = BTreeMap::new();
    if !permitted("ChatBridgeAdmin") && !permitted("ADMIN_CONNECTION_VIEW") {
        return Ok(out);
    }
    let state = state_now();
    out.insert("clockState".to_string(), Value::string(state.as_str()));
    out.insert("unsure".to_string(), Value::Bool(state.unsure()));
    out.insert("clockText".to_string(), Value::string(localized(clock_text(state))));
    Ok(out)
}

/// The networks whose radios take their clock from the server (a radio running Meshtastic keeps its own); a row with
/// no network is MeshCore's.
const CLOCK_NETWORKS: [&str; 1] = ["MnMeshCore"];

/// The radios of bridges not disabled whose clock is set from the server, with whether each is set anyway.
fn live_radios(facade: &EntityFacade) -> Result<Vec<(String, bool)>, LibError> {
    let rows = facade.find(RADIO)?.disable_authz().list()?;
    let mut radios = Vec::new();
    for row in rows.values() {
        let network = text_of(row, "networkEnumId").unwrap_or_else(|| CLOCK_NETWORKS[0].to_string());
        if !CLOCK_NETWORKS.contains(&network.as_str()) {
            continue;
        }
        let bridge_id = text_of(row, "chatBridgeId").unwrap_or_default();
        let disabled = facade
            .find(BRIDGE)?
            .eq("chatBridgeId", Value::string(&bridge_id))
            .disable_authz()
            .one()?
            .and_then(|bridge| text_of(&bridge, "statusId"))
            .is_some_and(|status| status == "CbsDisabled");
        if !disabled {
            radios.push((
                text_of(row, "radioName")
                    .or_else(|| text_of(row, "meshRadioId"))
                    .unwrap_or_default(),
                text_of(row, "clockAnyway").as_deref() == Some("Y"),
            ));
        }
    }
    Ok(radios)
}

/// `check#ClockReadiness`, the readiness provider `chat.meshClock` (`ADMIN_CONNECTION_VIEW` or a bridge
/// administrator): one check, a warning (`CLOCK_UNSURE`) while mesh radios are attached and this server's clock is not
/// synchronized, ready otherwise.
fn check_clock_readiness(parameters: &BTreeMap<String, Value>, facade: &EntityFacade) -> Out {
    if param(parameters, "providerKey").as_deref() != Some(PROVIDER) {
        return Err(LibError::new(format!(
            "Unknown clock readiness check {}",
            param(parameters, "providerKey").unwrap_or_default()
        )));
    }
    if !permitted("ChatBridgeAdmin") && !permitted("ADMIN_CONNECTION_VIEW") {
        // a refusal of the caller (403), not a fault; Readiness.js reads its reason code
        return Err(crate::context::Error::of_kind(
            crate::context::ErrorKind::Unauthorized,
            "PERMISSION_DENIED: ADMIN_CONNECTION_VIEW is required",
        )
        .into());
    }
    let state = state_now();
    let radios = live_radios(facade)?;
    let (ready, reason, message) = match (radios.is_empty(), state.unsure()) {
        (true, _) => (true, None, localized("No mesh radio is attached")),
        (false, true) => {
            let anyway: Vec<&str> = radios
                .iter()
                .filter(|(_, anyway)| *anyway)
                .map(|(name, _)| name.as_str())
                .collect();
            let mut message = localized(clock_text(state));
            if !anyway.is_empty() {
                message = format!("{message} · {}: {}", localized("set anyway"), anyway.join(", "));
            }
            (false, Some("CLOCK_UNSURE"), message)
        }
        (false, false) => (true, None, localized(clock_text(state))),
    };
    let mut check = moqui_lib::object::ValueMap::default();
    check.insert("checkKey".to_string(), Value::string(PROVIDER));
    check.insert("title".to_string(), Value::string(localized("Server clock")));
    check.insert(
        "state".to_string(),
        Value::string(if ready { "ready" } else { "warning" }),
    );
    check.insert("reasonCode".to_string(), reason.map_or(Value::Null, Value::string));
    check.insert("message".to_string(), Value::string(message));
    check.insert("subject".to_string(), Value::string(localized("Instance")));
    let mut out = BTreeMap::new();
    out.insert("checks".to_string(), Value::List(vec![Value::Map(check)]));
    Ok(out)
}

/// `store#RadioClock` (a bridge administrator): `clockAnyway` Y sets radio `meshRadioId`'s clock from this server's
/// even while it is not synchronized; N (the default) does not.
fn store_radio_clock(parameters: &BTreeMap<String, Value>, facade: &EntityFacade) -> Out {
    if !permitted("ChatBridgeAdmin") {
        refuse("Chat bridges are for administrators");
        return Ok(BTreeMap::new());
    }
    let Some(radio_id) = param(parameters, "meshRadioId") else {
        refuse("No such radio");
        return Ok(BTreeMap::new());
    };
    let anyway = param(parameters, "clockAnyway").as_deref() == Some("Y");
    let changed = facade
        .find(RADIO)?
        .eq("meshRadioId", Value::string(&radio_id))
        .disable_authz()
        .update_all(vec![(
            "clockAnyway".to_string(),
            Value::string(if anyway { "Y" } else { "N" }),
        )])?;
    if changed == 0 {
        refuse("No such radio");
        return Ok(BTreeMap::new());
    }
    // who set a radio's clock to come from an unsure one, and when (a radio's clock never goes back)
    let user = crate::user::current_user_id().ok().flatten().unwrap_or_default();
    let message = format!(
        "Mesh radio {radio_id}: its clock {} by {user}",
        if anyway {
            "is set from this server's even while that is not synchronized"
        } else {
            "is set only from a synchronized clock"
        }
    );
    // the field's audit log keeps the change with its user (ChatEntities.xml enable-audit-log)
    tracing::warn!("{message}");
    Ok(BTreeMap::new())
}

#[cfg(test)]
#[path = "clock_sync_tests.rs"]
mod tests;
