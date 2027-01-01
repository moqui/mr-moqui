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

//! Admin commands over a mesh (plans/archive/Chat-Mesh.md §4.6, CM6; docs/tools/Chat-Commands.md#admin-over-a-mesh):
//! the command line's commands and `assist` from a registered address (`moqui.chat.ChatAddress`), and the registered
//! commands' confirmations. Off by default. Each of the plan's seven must hold, each checked here or in its one place:
//!
//! 1. **The instance allows it**: `chat/mesh@admin-commands` ([`level`]): `off`, `registered` or `admin`.
//! 2. **The user may**: `MESH_ADMIN` (sealed), and `SSH_SHELL` for the command line's commands ([`gate`]).
//! 3. **The user turned it on for this address**, over IP with a strong sign-in in the last hour
//!    (`enable#AddressAdmin`), until its end date if it has one.
//! 4. **The session is unlocked** (`unlock <code>`, or `unlock` alone for a user with the trusted mark,
//!    `MeshAdminTrust`): that address's alone, for `chat/mesh@admin-session-minutes`, ended by `lock`, `lock all`,
//!    its time, and any refusal ([`unlock`], [`end_sessions`]).
//! 5. **Each changing command is confirmed**: `confirm <n>: <summary>`, run only when the same address sends `<n>`
//!    within `chat/mesh@confirm-seconds` ([`new_confirm`], [`take_confirm`]).
//! 6. **No replays** ([`accept`]): a line's sender timestamp may not be earlier than the last accepted from the address
//!    (two in one second share one, CM0), a line seen before (the hash of address, timestamp and text) is dropped, and
//!    an address with an app's command key needs the ` ~<counter>.<mac>` suffix ([`command_mac`]). The adapter accepts a
//!    line before it posts it; the node finds the accepted line by the event id it was posted under
//!    (`MeshAdminLine.externalEventId`, [`line_of`]), so a bridged line with none met no check.
//! 7. **A direct message over a trusted link**: the adapter's `sender_verified` and a line it accepted from a direct
//!    message whose sender resolved to one contact ([`GateFacts::verified_direct`]).
//!
//! Around them: failures (a wrong code, a bad MAC, an earlier timestamp, a wrong confirmation) double the wait before
//! the next try from 30 seconds to an hour, never a lockout, and the tenth tells the administrators; every unlock is
//! told to the user's devices and the administrators; each session, command, confirmation and refusal is a
//! `TerminalSession` row (kinds `mesh-session` and `mesh-command`, never arguments); `lock all` turns admin off for all
//! the user's addresses until turned on again over IP. Nothing here is offered over a mesh: the switches, the mark and
//! the command key are set only from a signed-in request.
//!
//! A replay (a line seen before, an earlier timestamp, a counter not past the last) is dropped and audited, never a
//! failure, so a recorded line sent again cannot lock its holder out. Within a session the command line has the user's
//! full authority, as the plan intends, but its commands run marked ([`mesh_origin`]): under the mark the entity layer
//! refuses the writes that would widen the session's own access ([`guarded_write`]), the conf is not changed, and
//! `require#RecentAuth` is not passed for disabled authorization.

use std::collections::BTreeMap;
use std::sync::atomic::{AtomicBool, Ordering};

use base64::Engine as _;
use moqui_db::sql::Condition;
use moqui_lib::error::Error as LibError;
use moqui_lib::object::{to_plain_string, Value};
use sha2::Digest;

use super::chat_bridge::{int_of, millis_of, now_millis, param, stamp, text_of};
use crate::context::{ExecutionContext, ExecutionContextFactory};
use crate::entity::{EntityFacade, EntityValue};

pub(in crate::service) fn register(
    map: &mut BTreeMap<&'static str, crate::service::rust_services::RustServiceFn>,
) -> Result<(), String> {
    rust_service!(map, accept_line)?;
    rust_service!(map, unlock_session)?;
    rust_service!(map, lock_session)?;
    rust_service!(map, get_where)?;
    rust_service!(map, check_confirm_pending)?;
    rust_service!(map, get_my_mesh_admin)?;
    rust_service!(map, enable_address_admin)?;
    rust_service!(map, disable_address_admin)?;
    rust_service!(map, lock_all_addresses)?;
    rust_service!(map, create_command_key)?;
    rust_service!(map, end_device_command_key)?;
    rust_service!(map, find_mesh_admins)?;
    rust_service!(map, grant_admin_trust)?;
    rust_service!(map, end_admin_trust)?;
    Ok(())
}

/// The sealed permission of admin commands over a mesh.
pub const MESH_ADMIN: &str = "MESH_ADMIN";
/// The sealed permission to set the trusted mark on another user, and to lock all of anyone's addresses.
pub const MESH_ADMIN_TRUST: &str = "MESH_ADMIN_TRUST";
/// The one answer of every refusal, as chat commands give it.
pub const REFUSED: &str = super::chat_command::REFUSED;
/// A strong sign-in (a password and a second factor, or SSO) this recent turns admin on for an address.
pub const ENABLE_STRONG_AUTH_MILLIS: i64 = 3_600_000;
/// Failures in a row past which the administrators are told (and at each such count again).
pub const NOTIFY_FAILURES: i64 = 10;
/// The first wait after a failure, doubled at each, to [`BACKOFF_MAX_SECONDS`].
pub const BACKOFF_FIRST_SECONDS: i64 = 30;
pub const BACKOFF_MAX_SECONDS: i64 = 3600;
/// How long a line's hash is kept to drop it when seen again.
const SEEN_KEEP_MILLIS: i64 = 24 * 3_600_000;
/// How long that of a line known by its packet's id is kept: no order of time drops it later.
const PACKET_KEEP_MILLIS: i64 = 30 * 24 * 3_600_000;
/// What the command MAC is over, before the counter and the text.
pub const MAC_LABEL: &[u8] = b"moqui-mesh-cmd";

const ADDRESS: &str = "moqui.chat.ChatAddress";
const TRUST: &str = "moqui.chat.MeshAdminTrust";
const SESSION: &str = "moqui.chat.MeshAdminSession";
const LINE: &str = "moqui.chat.MeshAdminLine";
const CONFIRM: &str = "moqui.chat.MeshAdminConfirm";
const RUN_MARK: &str = "moqui.chat.MeshAdminRun";
const ACCOUNT: &str = "moqui.security.UserAccount";
/// The notice of a radio's admin session, and of admin turned off from one.
const UNLOCK_TOPIC: &str = "MeshAdminUnlock";

// ---- the instance's switch ----

/// `chat/mesh@admin-commands`.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, PartialOrd, Ord)]
pub enum Level {
    /// No command from a bridged sender.
    #[default]
    Off,
    /// The registered commands only.
    Registered,
    /// The command line's commands and `assist` too, inside an unlocked admin session.
    Admin,
}

impl Level {
    /// The setting's value; None for one it does not name (empty is `off`).
    #[must_use]
    pub fn parse(text: &str) -> Option<Self> {
        match text.trim() {
            "" | "off" => Some(Level::Off),
            "registered" => Some(Level::Registered),
            "admin" => Some(Level::Admin),
            _ => None,
        }
    }
}

static BAD_LEVEL_LOGGED: AtomicBool = AtomicBool::new(false);

/// The instance's `chat/mesh@admin-commands`: any value but `off`, `registered` and `admin` is `off`, logged as an
/// error (once a process).
#[must_use]
pub fn level(factory: &ExecutionContextFactory) -> Level {
    let text = crate::context::conf_env::setting_on(factory, "chat/mesh@admin-commands");
    Level::parse(&text).unwrap_or_else(|| {
        if !BAD_LEVEL_LOGGED.swap(true, Ordering::Relaxed) {
            tracing::error!(
                "chat/mesh@admin-commands is {text:?}, which is none of off, registered or admin: commands over a mesh are off"
            );
        }
        Level::Off
    })
}

/// Say at start that a server takes admin commands over a mesh, as a dev server with the remote terminal does.
pub fn log_at_start(factory: &ExecutionContextFactory) {
    match level(factory) {
        Level::Admin => tracing::warn!(
            "chat/mesh@admin-commands is admin: holders of MESH_ADMIN may run the command line's commands and assist from a \
             registered mesh address, inside an unlocked admin session (plans/archive/Chat-Mesh.md §4.6)"
        ),
        Level::Registered => tracing::info!("chat/mesh@admin-commands is registered: registered chat commands over a mesh"),
        Level::Off => {}
    }
}

fn session_minutes(factory: &ExecutionContextFactory) -> i64 {
    crate::context::conf_env::setting_on(factory, "chat/mesh@admin-session-minutes")
        .parse::<i64>()
        .ok()
        .filter(|minutes| *minutes > 0)
        .unwrap_or(10)
}

fn confirm_seconds(factory: &ExecutionContextFactory) -> i64 {
    crate::context::conf_env::setting_on(factory, "chat/mesh@confirm-seconds")
        .parse::<i64>()
        .ok()
        .filter(|seconds| *seconds > 0)
        .unwrap_or(60)
}

// ---- the gate ----

/// What a bridged line asks to run.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Kind {
    /// A registered command (`moqui.chat.ChatCommand`), `changing` as its row says.
    Registered { changing: bool },
    /// One of the command line's commands: `service`, `cache clear` and `js` are changing; `entity` (a find) and
    /// `status` are not ([`command_line_changing`]).
    CommandLine { changing: bool },
    /// `assist`: its writes come back as approvals, each its own confirmation.
    Assist,
}

/// Whether a command line verb changes something: every `service` call (a name does not say whether it writes),
/// `cache clear` and `js`. `entity` in chat only finds, and `status` only reads.
#[must_use]
pub fn command_line_changing(verb: &str) -> bool {
    !matches!(verb, "entity" | "status")
}

/// What the gate knows of a bridged line.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct GateFacts {
    /// 1: `chat/mesh@admin-commands`.
    pub level: Level,
    /// 2: the user holds `MESH_ADMIN`.
    pub mesh_admin: bool,
    /// 2: the user holds `SSH_SHELL` (the command line's commands).
    pub ssh_shell: bool,
    /// 3: the address has admin on and not past its end date.
    pub address_admin_on: bool,
    /// 4: an unlocked session of this address is open.
    pub session_open: bool,
    /// 5: this run is the one its confirmation number asked for.
    pub confirmed: bool,
    /// 6: the line passed the replay checks (the adapter accepted it: a `MeshAdminLine` of its event).
    pub line_accepted: bool,
    /// 7: the bridge's adapter verified its sender (a direct message over a trusted link: never a channel, never a
    /// prefix two contacts share).
    pub verified_direct: bool,
}

/// What the gate says of a bridged line.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Gate {
    Run,
    /// Ask the address for its confirmation number first.
    Confirm,
    /// The vague refusal; the reason is the audit's.
    Refuse(&'static str),
}

/// The checks of §4.6 for a line from a bridge, in one place.
#[must_use]
pub fn gate(kind: Kind, facts: &GateFacts) -> Gate {
    if !facts.verified_direct {
        return Gate::Refuse("not a direct message over a trusted link");
    }
    match kind {
        Kind::Registered { changing } => {
            if facts.level < Level::Registered {
                return Gate::Refuse("chat/mesh@admin-commands is off");
            }
            if changing {
                if !facts.line_accepted {
                    return Gate::Refuse("a changing command from a line that met no replay check");
                }
                if !facts.confirmed {
                    return Gate::Confirm;
                }
            }
            Gate::Run
        }
        Kind::CommandLine { .. } | Kind::Assist => {
            if facts.level < Level::Admin {
                return Gate::Refuse("chat/mesh@admin-commands is not admin");
            }
            if !facts.mesh_admin {
                return Gate::Refuse("a user without MESH_ADMIN");
            }
            if matches!(kind, Kind::CommandLine { .. }) && !facts.ssh_shell {
                return Gate::Refuse("a user without SSH_SHELL");
            }
            if !facts.line_accepted {
                return Gate::Refuse("a line that met no replay check");
            }
            if !facts.address_admin_on {
                return Gate::Refuse("admin is not on for the address");
            }
            if !facts.session_open {
                return Gate::Refuse("no unlocked admin session of the address");
            }
            if matches!(kind, Kind::CommandLine { changing: true }) && !facts.confirmed {
                return Gate::Confirm;
            }
            Gate::Run
        }
    }
}

// ---- the command MAC (§4.6, decided 2026-12-01) ----

/// The MAC of a command line under an app's command key: the first 8 bytes of HMAC-SHA256 over [`MAC_LABEL`], a zero
/// byte, the counter as 4 bytes big-endian and the text before the suffix, in unpadded base64url (11 characters).
#[must_use]
pub fn command_mac(key: &[u8], counter: u32, text: &str) -> String {
    use hmac::{KeyInit as _, Mac as _};
    let Ok(mut mac) = hmac::Hmac::<sha2::Sha256>::new_from_slice(key) else {
        return String::new();
    };
    mac.update(MAC_LABEL);
    mac.update(&[0]);
    mac.update(&counter.to_be_bytes());
    mac.update(text.as_bytes());
    let tag = mac.finalize().into_bytes();
    base64::engine::general_purpose::URL_SAFE_NO_PAD.encode(tag.get(..8).unwrap_or_default())
}

/// A line and its ` ~<counter>.<mac>` suffix, when it ends with one: the text before it, the counter and the MAC.
#[must_use]
pub fn split_mac(line: &str) -> (&str, Option<(u32, &str)>) {
    let trimmed = line.trim_end();
    let Some(at) = trimmed.rfind(" ~") else {
        return (line, None);
    };
    let suffix = trimmed.get(at + 2..).unwrap_or_default();
    let Some((counter, mac)) = suffix.split_once('.') else {
        return (line, None);
    };
    let base64url = |c: char| c.is_ascii_alphanumeric() || c == '-' || c == '_';
    let well_formed = !counter.is_empty()
        && counter.bytes().all(|b| b.is_ascii_digit())
        && mac.len() == 11
        && mac.chars().all(base64url);
    match (well_formed, counter.parse::<u32>()) {
        (true, Ok(counter)) => (trimmed.get(..at).unwrap_or_default(), Some((counter, mac))),
        _ => (line, None),
    }
}

/// Whether `mac` is the MAC of `text` at `counter` under `key`, compared in constant time.
fn mac_good(key: &[u8], counter: u32, text: &str, mac: &str) -> bool {
    use subtle::ConstantTimeEq as _;
    let want = command_mac(key, counter, text);
    !want.is_empty() && bool::from(want.as_bytes().ct_eq(mac.as_bytes()))
}

/// 32 random bytes, a new command key, in unpadded base64url.
///
/// # Errors
///
/// When the system has no randomness to give.
pub fn new_command_key() -> Result<String, LibError> {
    let mut key = [0_u8; 32];
    getrandom::fill(&mut key).map_err(|error| LibError::new(format!("no randomness for a command key: {error}")))?;
    Ok(base64::engine::general_purpose::URL_SAFE_NO_PAD.encode(key))
}

// ---- failures ----

/// The wait after `failures` failures in a row: 30 seconds after the first, doubled at each, at most an hour.
#[must_use]
pub fn backoff_seconds(failures: i64) -> i64 {
    if failures <= 0 {
        return 0;
    }
    let doublings = u32::try_from((failures - 1).min(20)).unwrap_or(20);
    BACKOFF_FIRST_SECONDS
        .saturating_mul(1_i64 << doublings)
        .min(BACKOFF_MAX_SECONDS)
}

/// What a line's own packet carries that tells it from its sender's other lines, never made from when it was heard but
/// where it carries nothing.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Sent {
    /// The sender's own timestamp, in seconds, which gives the order of its lines too (MeshCore).
    At(i64),
    /// The sender's id for the packet, which says nothing of the order (Meshtastic).
    Packet(i64),
    /// Nothing: when it was heard, in seconds.
    Heard(i64),
}

impl Sent {
    /// From the parameters `senderStamp` and `packetId`, of which the adapter gives what the message carries.
    fn of(parameters: &Parameters, now: i64) -> Self {
        let number = |name: &str| param(parameters, name).and_then(|text| text.parse::<i64>().ok());
        match (number("senderStamp"), number("packetId")) {
            (Some(stamp), _) => Sent::At(stamp),
            (None, Some(id)) => Sent::Packet(id),
            (None, None) => Sent::Heard(now / 1000),
        }
    }

    /// The sender's own time, when the line carries one.
    fn stamp(self) -> Option<i64> {
        match self {
            Sent::At(stamp) => Some(stamp),
            Sent::Packet(_) | Sent::Heard(_) => None,
        }
    }

    /// How long the line's hash is kept.
    fn keep_millis(self) -> i64 {
        match self {
            Sent::Packet(_) => PACKET_KEEP_MILLIS,
            Sent::At(_) | Sent::Heard(_) => SEEN_KEEP_MILLIS,
        }
    }
}

/// The hash a line is seen once by: its address, its sender timestamp (else its packet's id) and its text as it came.
#[must_use]
pub fn line_hash(address_id: &str, sent: Sent, raw: &str) -> String {
    let mark = match sent {
        Sent::At(stamp) => stamp.to_string(),
        Sent::Packet(id) => format!("p{id:08x}"),
        Sent::Heard(at) => format!("h{at}"),
    };
    let mut digest = sha2::Sha256::new();
    digest.update(address_id.as_bytes());
    digest.update(b"\n");
    digest.update(mark.as_bytes());
    digest.update(b"\n");
    digest.update(raw.as_bytes());
    digest.finalize().iter().map(|byte| format!("{byte:02x}")).collect()
}

/// A confirmation in a line: `<n>` (yes) or `no <n>`, four digits.
#[must_use]
pub fn confirmation_of(text: &str) -> Option<(bool, String)> {
    let text = text.trim();
    let four = |word: &str| word.len() == 4 && word.bytes().all(|b| b.is_ascii_digit());
    if four(text) {
        return Some((true, text.to_string()));
    }
    let (first, rest) = text.split_once(char::is_whitespace)?;
    (first.eq_ignore_ascii_case("no") && four(rest.trim())).then(|| (false, rest.trim().to_string()))
}

// ---- the address ----

/// A registered address as the admin path reads it.
#[derive(Clone, Debug, Default)]
pub struct Address {
    pub chat_address_id: String,
    pub user_id: String,
    pub address_name: String,
    pub fingerprint: String,
    pub chat_bridge_id: String,
    pub active: bool,
    pub admin_enabled: bool,
    pub admin_thru: Option<i64>,
    pub last_stamp: Option<i64>,
    pub failures: i64,
    pub next_try: Option<i64>,
    pub key: Key,
    pub last_counter: i64,
}

/// An address's command key, as read.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub enum Key {
    /// None: its lines carry no MAC.
    #[default]
    None,
    /// 32 bytes.
    Good(Vec<u8>),
    /// One is kept but does not read as 32 bytes (it did not decrypt, or was written wrong): every command line from
    /// the address is refused, never let through without a MAC.
    Unreadable,
}

impl Address {
    fn of(row: &EntityValue) -> Self {
        let key = match text_of(row, "commandKey") {
            None => Key::None,
            Some(text) => match base64::engine::general_purpose::URL_SAFE_NO_PAD.decode(text) {
                Ok(key) if key.len() == 32 => Key::Good(key),
                _ => Key::Unreadable,
            },
        };
        Self {
            chat_address_id: text_of(row, "chatAddressId").unwrap_or_default(),
            user_id: text_of(row, "userId").unwrap_or_default(),
            address_name: text_of(row, "addressName").unwrap_or_default(),
            fingerprint: text_of(row, "fingerprint").unwrap_or_default(),
            chat_bridge_id: text_of(row, "chatBridgeId").unwrap_or_default(),
            active: text_of(row, "thruDate").is_none(),
            admin_enabled: text_of(row, "adminEnabled").as_deref() == Some("Y"),
            admin_thru: millis_of(row, "adminThruDate"),
            last_stamp: int_of(row, "lastSenderStamp"),
            failures: int_of(row, "failureCount").unwrap_or(0),
            next_try: millis_of(row, "nextAttemptDate"),
            key,
            last_counter: int_of(row, "lastCounter").unwrap_or(0),
        }
    }

    /// Admin is on for it now: linked, turned on, and not past its end date.
    #[must_use]
    pub fn admin_on(&self, now: i64) -> bool {
        self.active && self.admin_enabled && self.admin_thru.is_none_or(|thru| thru > now)
    }

    fn name(&self) -> String {
        if self.address_name.is_empty() {
            self.fingerprint.clone()
        } else {
            format!("{} ({})", self.address_name, self.fingerprint)
        }
    }
}

fn load_address(facade: &EntityFacade, address_id: &str) -> Result<Option<Address>, LibError> {
    Ok(facade
        .find(ADDRESS)?
        .eq("chatAddressId", Value::string(address_id))
        .disable_authz()
        .one()?
        .map(|row| Address::of(&row)))
}

/// The networks a registered mesh address may be of (crates/moqui-channels/src/mesh/drivers): MeshCore's and a radio
/// running Meshtastic's (CM11b).
const MESH_NETWORKS: [&str; 2] = ["MnMeshCore", "MnMeshtastic"];

/// The network of bridge `bridge_id`'s radio, as its `MeshRadio` row names it.
fn network_of_bridge(facade: &EntityFacade, bridge_id: &str) -> Result<Option<String>, LibError> {
    if bridge_id.trim().is_empty() {
        return Ok(None);
    }
    let row = facade
        .find("moqui.chat.MeshRadio")?
        .eq("chatBridgeId", Value::string(bridge_id))
        .disable_authz()
        .one()?;
    Ok(row
        .and_then(|row| text_of(&row, "networkEnumId"))
        .filter(|network| MESH_NETWORKS.contains(&network.as_str())))
}

/// The linked address of a mesh key (hex), of the network of the radio it came through (`bridge_id`), else of any mesh
/// network: a key heard by one network's radio is never another network's address.
fn address_of_key(facade: &EntityFacade, key: &str, bridge_id: &str) -> Result<Option<Address>, LibError> {
    let networks = match network_of_bridge(facade, bridge_id)? {
        Some(network) => vec![network],
        None => MESH_NETWORKS.iter().map(|network| (*network).to_string()).collect(),
    };
    for network in networks {
        let rows = facade
            .find(ADDRESS)?
            .eq("networkEnumId", Value::string(network))
            .eq("externalKey", Value::string(key.trim().to_ascii_lowercase()))
            .condition(Condition::is_null("thruDate"))
            .disable_authz()
            .list()?;
        if let Some(row) = rows.values().first() {
            return Ok(Some(Address::of(row)));
        }
    }
    Ok(None)
}

fn update_address(facade: &EntityFacade, address_id: &str, fields: Vec<(&str, Value)>) -> Result<(), LibError> {
    facade
        .find(ADDRESS)?
        .eq("chatAddressId", Value::string(address_id))
        .disable_authz()
        .update_all(fields.into_iter().map(|(name, value)| (name.to_string(), value)))?;
    Ok(())
}

fn username_of(facade: &EntityFacade, user_id: &str) -> String {
    facade
        .find(ACCOUNT)
        .and_then(|find| find.eq("userId", Value::string(user_id)).disable_authz().one())
        .ok()
        .flatten()
        .and_then(|row| text_of(&row, "username"))
        .unwrap_or_default()
}

/// The user's trusted mark in force now, if any.
fn trust_of(facade: &EntityFacade, user_id: &str, now: i64) -> Result<Option<EntityValue>, LibError> {
    let rows = facade
        .find(TRUST)?
        .eq("userId", Value::string(user_id))
        .disable_authz()
        .list()?;
    Ok(rows
        .values()
        .iter()
        .find(|row| {
            millis_of(row, "thruDate").is_none_or(|thru| thru > now)
                && millis_of(row, "fromDate").is_none_or(|from| from <= now)
        })
        .cloned())
}

// ---- audit and notices ----

/// An audit row, as the terminal's (`moqui.terminal.TerminalSession`): `kind` `mesh-session` or `mesh-command`, the
/// command's name and target, never its arguments. A row that cannot be written is logged.
fn audit(facade: &EntityFacade, address: &Address, kind: &str, text: &str, status: i64) {
    audit_row(
        facade,
        &address.user_id,
        kind,
        text,
        &format!("mesh bridge {}", address.chat_bridge_id),
        &format!("chat address {}", address.chat_address_id),
        status,
    );
}

/// An audit row of an action over IP on `user_id`'s mesh admin (the trusted mark), labelled `label`.
fn audit_user(facade: &EntityFacade, user_id: &str, kind: &str, text: &str, label: &str) {
    audit_row(facade, user_id, kind, text, "mesh admin over IP", label, 0);
}

fn audit_row(facade: &EntityFacade, user_id: &str, kind: &str, text: &str, from: &str, label: &str, status: i64) {
    let username = username_of(facade, user_id);
    tracing::info!("mesh admin, {label} of {username}: {text} (exit {status})");
    let written = (|| -> Result<(), LibError> {
        let mut row = facade.make_value("moqui.terminal.TerminalSession")?;
        row.set("terminalSessionId", Value::string(crate::user::random_string(22)?));
        if !user_id.is_empty() {
            row.set("userId", Value::string(user_id));
            row.set("username", Value::string(&username));
        }
        row.set("kind", Value::string(kind));
        row.set("commandLine", Value::string(text));
        row.set("clientIp", Value::string(from));
        row.set("label", Value::string(label));
        row.set("remote", Value::string("Y"));
        let now = crate::user::now_value();
        row.set("fromDate", now.clone());
        row.set("thruDate", now);
        row.set("exitStatus", Value::I64(status));
        row.create(facade)?;
        Ok(())
    })();
    if let Err(error) = written {
        tracing::error!("mesh admin: the audit row of '{text}' was not written: {error}");
    }
}

/// A notice to `user_id` (their devices) and to the administrators (group `ADMIN`).
fn notify(topic: &str, user_id: Option<&str>, title: &str) {
    let mut message = crate::notify::NotificationMessage::new();
    message
        .topic(topic)
        .user_group_id("ADMIN")
        .notification_type("warning")
        .title(title.replace(['$', '{', '}'], ""));
    if let Some(user_id) = user_id {
        message.user_id(user_id);
    }
    // where one's own radios are turned on and off
    if let (UNLOCK_TOPIC, Some(factory)) = (topic, factory_now()) {
        message.links(crate::screen::comms_roots::links(&factory, "/Settings/Chat", ""));
    }
    if let Err(error) = message.send() {
        tracing::error!("mesh admin: the notice '{title}' was not sent: {error}");
    }
}

// ---- failures ----

/// A failure of `address`: counted, the wait doubled, its sessions ended, audited, and told to the administrators at
/// each [`NOTIFY_FAILURES`] in a row.
fn fail(facade: &EntityFacade, address: &Address, why: &str, now: i64) {
    let failures = address.failures + 1;
    let next = now + backoff_seconds(failures) * 1000;
    if let Err(error) = update_address(
        facade,
        &address.chat_address_id,
        vec![("failureCount", Value::I64(failures)), ("nextAttemptDate", stamp(next))],
    ) {
        tracing::error!(
            "mesh admin: the failure of address {} was not counted: {error}",
            address.chat_address_id
        );
    }
    end_sessions(facade, address, "refused", now);
    audit(facade, address, "mesh-command", &format!("refused: {why}"), 2);
    if failures % NOTIFY_FAILURES == 0 {
        notify(
            "MeshAdminFailures",
            Some(&address.user_id),
            &format!(
                "{failures} failed admin tries in a row from radio {} of {}",
                address.name(),
                username_of(facade, &address.user_id)
            ),
        );
    }
}

// ---- sessions ----

/// An open session of an address.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Session {
    pub session_id: String,
    pub user_id: String,
    pub address_id: String,
    pub expire: i64,
}

/// The open session of `address_id` now, if any; one past its time is ended (`expired`) on the way.
///
/// # Errors
///
/// When the rows cannot be read.
pub fn open_session(facade: &EntityFacade, address_id: &str, now: i64) -> Result<Option<Session>, LibError> {
    let rows = facade
        .find(SESSION)?
        .eq("chatAddressId", Value::string(address_id))
        .condition(Condition::is_null("endedDate"))
        .disable_authz()
        .list()?;
    let mut open = None;
    for row in rows.values() {
        let expire = millis_of(row, "expireDate").unwrap_or(0);
        let session_id = text_of(row, "meshAdminSessionId").unwrap_or_default();
        if expire > now && open.is_none() {
            open = Some(Session {
                session_id,
                user_id: text_of(row, "userId").unwrap_or_default(),
                address_id: address_id.to_string(),
                expire,
            });
        } else {
            end_session_row(facade, &session_id, "expired", expire.min(now));
            if let Ok(Some(address)) = load_address(facade, address_id) {
                audit(facade, &address, "mesh-session", "session ended: expired", 0);
            }
        }
    }
    Ok(open)
}

/// The holder of session `session_id` when it is open now and its address still has admin on: (user, address). What a
/// mesh decider of an approval rests on; it lapses with the session.
///
/// # Errors
///
/// When the rows cannot be read.
pub fn session_holder(facade: &EntityFacade, session_id: &str, now: i64) -> Result<Option<(String, String)>, LibError> {
    let Some(row) = facade
        .find(SESSION)?
        .eq("meshAdminSessionId", Value::string(session_id))
        .disable_authz()
        .one()?
    else {
        return Ok(None);
    };
    let address_id = text_of(&row, "chatAddressId").unwrap_or_default();
    let open = text_of(&row, "endedDate").is_none() && millis_of(&row, "expireDate").is_some_and(|expire| expire > now);
    let user_id = text_of(&row, "userId").unwrap_or_default();
    let admin_on = load_address(facade, &address_id)?.is_some_and(|address| address.admin_on(now));
    // the gate's own checks again: the instance at admin, and the user still holding MESH_ADMIN
    let level_admin = super::chat_bridge::current_factory().is_some_and(|factory| level(&factory) == Level::Admin);
    let mesh_admin = crate::user::user_has_permission(&user_id, MESH_ADMIN).unwrap_or(false);
    Ok((open && admin_on && level_admin && mesh_admin).then_some((user_id, address_id)))
}

/// Whether agent run `run_id` was started by a line of address `address_id` (`MeshAdminLine.agentRunId`): only its
/// approvals are decided over the mesh, by that address's session.
///
/// # Errors
///
/// When the rows cannot be read.
pub fn run_noted(facade: &EntityFacade, run_id: &str, address_id: &str) -> Result<bool, LibError> {
    Ok(facade
        .find(LINE)?
        .eq("agentRunId", Value::string(run_id))
        .eq("chatAddressId", Value::string(address_id))
        .disable_authz()
        .count()?
        > 0)
}

fn end_session_row(facade: &EntityFacade, session_id: &str, reason: &str, at: i64) {
    let ended = facade.find(SESSION).and_then(|find| {
        find.eq("meshAdminSessionId", Value::string(session_id))
            .disable_authz()
            .update_all(vec![
                ("endedDate".to_string(), stamp(at)),
                ("endReason".to_string(), Value::string(reason)),
            ])
    });
    if let Err(error) = ended {
        tracing::error!("mesh admin: session {session_id} was not ended: {error}");
    }
}

/// End the open sessions of `address` (`reason`: lock, lock all, refused, admin), with their waiting confirmations.
pub fn end_sessions(facade: &EntityFacade, address: &Address, reason: &str, now: i64) {
    let rows = facade.find(SESSION).and_then(|find| {
        find.eq("chatAddressId", Value::string(&address.chat_address_id))
            .condition(Condition::is_null("endedDate"))
            .disable_authz()
            .list()
    });
    match rows {
        Ok(rows) => {
            for row in rows.values() {
                let session_id = text_of(row, "meshAdminSessionId").unwrap_or_default();
                end_session_row(facade, &session_id, reason, now);
                audit(facade, address, "mesh-session", &format!("session ended: {reason}"), 0);
            }
        }
        Err(error) => tracing::error!(
            "mesh admin: the sessions of address {} were not read: {error}",
            address.chat_address_id
        ),
    }
    settle_confirms(facade, &address.chat_address_id, "lapsed", now);
}

/// `lock all`: end every session of the user and turn admin off for all their addresses, until turned on again over
/// IP. `by` names who did it, for the audit.
///
/// # Errors
///
/// When the addresses cannot be read or written.
pub fn lock_all(facade: &EntityFacade, user_id: &str, by: &str, now: i64) -> Result<usize, LibError> {
    let rows = facade
        .find(ADDRESS)?
        .eq("userId", Value::string(user_id))
        .disable_authz()
        .list()?;
    let mut count = 0;
    for row in rows.values() {
        let address = Address::of(row);
        end_sessions(facade, &address, "lock all", now);
        if address.admin_enabled {
            update_address(
                facade,
                &address.chat_address_id,
                vec![("adminEnabled", Value::string("N"))],
            )?;
            count += 1;
        }
        audit(facade, &address, "mesh-session", &format!("lock all by {by}"), 0);
    }
    Ok(count)
}

// ---- accepting a line (6) ----

/// What [`accept`] made of a line.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Accepted {
    /// The line, its suffix taken off, accepted under `line_hash`.
    Line { line_hash: String, text: String },
    /// Dropped with no answer, audited: seen before, a counter not past the last, an earlier timestamp. A replay is
    /// not the sender's failure, so it neither counts nor ends a session: a recorded line sent again cannot lock its
    /// holder out.
    Dropped(&'static str),
    /// Refused, with the reason for the audit.
    Refused(&'static str),
    /// The sender's timestamp is past the server's clock by more than [`CLOCK_SKEW_SECONDS`]: refused, never kept as
    /// the last (which would drop the radio's own later lines), and the radio told its clock is ahead.
    ClockAhead,
    /// A line that changes what the radio follows, dropped as older than its last one, with a timestamp more than
    /// [`CLOCK_BEHIND_SECONDS`] before the server's clock: the radio told its clock is behind, at most once a day.
    ClockBehind,
    /// A command whose packet carried neither a time nor an id, from an address with no command key: nothing tells it
    /// from the same one heard again, so it is not taken, and the radio told.
    NoMark,
}

/// What the node answers a command it could not tell from one heard before ([`Accepted::NoMark`]).
pub const NO_MARK: &str = "Your radio's message came without its id, so commands are not taken from it.";

/// What the node answers `unlock` with no code where the messages carry no time of the sender's, and no command key
/// gives their order.
pub const UNLOCK_NEEDS_CODE: &str =
    "Your radio's messages carry no time, so unlock needs a code (unlock 123456), or a command key for this radio.";

/// How far past the server's clock a sender's timestamp may be: a radio set by hand, or one whose clock ran ahead.
pub const CLOCK_SKEW_SECONDS: i64 = 600;

/// What the node answers a radio whose clock is ahead ([`Accepted::ClockAhead`]).
pub const CLOCK_AHEAD: &str = "Your radio's clock is ahead of the server's: set it, then send again.";

/// How far before the server's clock a sender's timestamp is of a clock set wrong, not of a line late on its way.
pub const CLOCK_BEHIND_SECONDS: i64 = 3600;

/// What the node answers a radio whose clock is behind ([`Accepted::ClockBehind`]).
pub const CLOCK_BEHIND: &str = "Your radio's clock is behind the server's: set it, then send again.";

/// How [`accept`] reads a line.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Mode {
    /// A command line, `unlock` or `where`: every check.
    Command,
    /// `lock`, `lock all`: only taking access away, so dropped when seen before or older than the last, and never
    /// refused or counted for the wait or the MAC.
    Lock,
}

/// The replay checks of a line from `address` (§4.6 item 6) heard through `bridge_id`, and the app's MAC: from a radio
/// whose link is trusted (§4.6 item 7, the bridge's `sender_verified`); not while it waits after failures; a line seen
/// before (its hash) dropped; with a command key, the ` ~<counter>.<mac>` suffix good (a key that does not read refuses
/// every line), and a counter not past the last dropped; a sender timestamp earlier than the last accepted dropped. On a
/// network whose messages carry no time, the hash is over the packet's id and kept longer, and only the counter gives an
/// order; a command to be posted with neither a time, an id nor a key is not taken ([`Accepted::NoMark`]). A
/// bad or missing MAC is a failure ([`fail`]). An accepted line is kept (`MeshAdminLine`, with the bridge it came
/// through) under `event_id`, the id it is posted as, when it is to be posted.
///
/// # Errors
///
/// When the rows cannot be read or written.
#[allow(clippy::too_many_arguments)]
pub fn accept(
    facade: &EntityFacade,
    address: &Address,
    bridge_id: &str,
    sent: Sent,
    raw: &str,
    event_id: Option<&str>,
    mode: Mode,
    now: i64,
) -> Result<Accepted, LibError> {
    if !link_trusted(facade, bridge_id) {
        audit(
            facade,
            address,
            "mesh-command",
            "refused: not a trusted link to the radio",
            2,
        );
        return Ok(Accepted::Refused("not a trusted link to the radio"));
    }
    if mode == Mode::Command && address.next_try.is_some_and(|next| next > now) {
        audit(facade, address, "mesh-command", "refused: waiting after failures", 2);
        return Ok(Accepted::Refused("waiting after failures"));
    }
    let hash = line_hash(&address.chat_address_id, sent, raw);
    forget_seen(facade, &address.chat_address_id, address.last_stamp, now)?;
    let seen = facade
        .find(LINE)?
        .eq("lineHash", Value::string(&hash))
        .disable_authz()
        .one()?;
    let drop = |why: &'static str| {
        audit(facade, address, "mesh-command", &format!("dropped: {why}"), 2);
        Ok(Accepted::Dropped(why))
    };
    if seen.is_some() {
        return drop("a line seen before");
    }
    // a radio whose clock is ahead: its command refused and the radio told; a lock taken, since it only takes access
    // away; neither kept as the last timestamp
    let ahead = sent
        .stamp()
        .is_some_and(|stamp| stamp > now / 1000 + CLOCK_SKEW_SECONDS);
    if ahead && mode == Mode::Command {
        audit(
            facade,
            address,
            "mesh-command",
            "refused: a sender clock ahead of the server's",
            2,
        );
        return Ok(Accepted::ClockAhead);
    }
    let unmarked = matches!(sent, Sent::Heard(_)) && matches!(address.key, Key::None);
    if unmarked && event_id.is_some() && mode == Mode::Command {
        audit(
            facade,
            address,
            "mesh-command",
            "refused: a message with no time and no packet id",
            2,
        );
        return Ok(Accepted::NoMark);
    }
    let (text, counter) = match (&address.key, mode) {
        (_, Mode::Lock) | (Key::None, _) => (split_mac(raw).0.trim().to_string(), None),
        (Key::Unreadable, Mode::Command) => {
            audit(
                facade,
                address,
                "mesh-command",
                "refused: a command key that does not read",
                2,
            );
            return Ok(Accepted::Refused("a command key that does not read"));
        }
        (Key::Good(key), Mode::Command) => match split_mac(raw) {
            (_, None) => {
                fail(facade, address, "no command MAC", now);
                return Ok(Accepted::Refused("no command MAC"));
            }
            (text, Some((counter, mac))) => {
                if !mac_good(key, counter, text, mac) {
                    fail(facade, address, "a bad command MAC", now);
                    return Ok(Accepted::Refused("a bad command MAC"));
                }
                if i64::from(counter) <= address.last_counter {
                    return drop("a command counter used before");
                }
                (text.trim().to_string(), Some(counter))
            }
        },
    };
    if matches!((sent.stamp(), address.last_stamp), (Some(stamp), Some(last)) if stamp < last) {
        return drop("an earlier sender timestamp");
    }
    let mut row = facade.make_value(LINE)?;
    row.set("lineHash", Value::string(&hash));
    row.set("chatAddressId", Value::string(&address.chat_address_id));
    row.set("chatBridgeId", Value::string(bridge_id));
    if let Some(event_id) = event_id {
        row.set("externalEventId", Value::string(event_id));
    }
    if let Some(stamp) = sent.stamp() {
        row.set("senderStamp", Value::I64(stamp));
    }
    if let Some(counter) = counter {
        row.set("commandCounter", Value::I64(i64::from(counter)));
    }
    row.set("acceptedDate", stamp(now));
    row.set("expireDate", stamp(now + sent.keep_millis()));
    row.create(facade)?;
    let mut fields = Vec::new();
    if let Some(stamp) = sent.stamp().filter(|_| !ahead) {
        fields.push(("lastSenderStamp", Value::I64(stamp)));
    }
    if let Some(counter) = counter {
        fields.push(("lastCounter", Value::I64(i64::from(counter))));
    }
    if !fields.is_empty() {
        update_address(facade, &address.chat_address_id, fields)?;
    }
    Ok(Accepted::Line { line_hash: hash, text })
}

/// The replay checks of a line that only changes what a radio follows (`follow`, `unfollow`, `quiet`), from the
/// registered `address` of `key`, or from a key linked to no one that is in rooms: a line seen before, or older than the
/// last of its sender, dropped, which the log says; a clock ahead of the server's told, and one far behind once a day. A
/// timestamp ahead of the server's clock is nobody's last. Nothing a command needs besides: no trusted link, no
/// MAC and no wait after failures. An address's last timestamp, which its commands go by, moves on only by a trusted
/// link.
fn accept_follow(
    facade: &EntityFacade,
    address: Option<&Address>,
    key: &str,
    bridge_id: &str,
    sent: Sent,
    raw: &str,
    now: i64,
) -> Result<Accepted, LibError> {
    // an address by its id, a key by its first 39 digits (an id's length)
    let holder = address.map_or_else(
        || format!("x{}", key.chars().take(39).collect::<String>()),
        |address| address.chat_address_id.clone(),
    );
    let kept = facade
        .find(LINE)?
        .eq("chatAddressId", Value::string(&holder))
        .disable_authz()
        .list()?;
    let latest = now / 1000 + CLOCK_SKEW_SECONDS;
    let last = kept
        .values()
        .iter()
        .filter_map(|row| int_of(row, "senderStamp"))
        .chain(address.and_then(|address| address.last_stamp))
        .filter(|stamp| *stamp <= latest)
        .max();
    forget_seen(facade, &holder, last, now)?;
    let hash = line_hash(&holder, sent, raw);
    let seen = facade
        .find(LINE)?
        .eq("lineHash", Value::string(&hash))
        .disable_authz()
        .one()?;
    let drop = |why: &'static str| {
        tracing::info!("mesh: a line of {holder} that changes what it follows, dropped: {why}");
        Accepted::Dropped(why)
    };
    if seen.is_some() {
        return Ok(drop("a line seen before"));
    }
    if sent.stamp().is_some_and(|stamp| stamp > latest) {
        return Ok(Accepted::ClockAhead);
    }
    if let (Some(sent_at), Some(last)) = (sent.stamp(), last) {
        if sent_at < last {
            let dropped = drop("an earlier sender timestamp");
            let is_behind = sent_at < now / 1000 - CLOCK_BEHIND_SECONDS;
            if is_behind && told_today(facade, &holder, bridge_id, now)? {
                return Ok(Accepted::ClockBehind);
            }
            return Ok(dropped);
        }
    }
    let mut row = facade.make_value(LINE)?;
    row.set("lineHash", Value::string(&hash));
    row.set("chatAddressId", Value::string(&holder));
    row.set("chatBridgeId", Value::string(bridge_id));
    if let Some(stamp) = sent.stamp() {
        row.set("senderStamp", Value::I64(stamp));
    }
    row.set("acceptedDate", stamp(now));
    row.set("expireDate", stamp(now + sent.keep_millis()));
    row.create(facade)?;
    if let (Some(address), Some(stamp)) = (address, sent.stamp()) {
        if link_trusted(facade, bridge_id) {
            update_address(
                facade,
                &address.chat_address_id,
                vec![("lastSenderStamp", Value::I64(stamp))],
            )?;
        }
    }
    Ok(Accepted::Line {
        line_hash: hash,
        text: raw.trim().to_string(),
    })
}

/// Whether `holder` may be told now that its clock is behind, noted for a day (a row beside its lines, with no timestamp).
fn told_today(facade: &EntityFacade, holder: &str, bridge_id: &str, now: i64) -> Result<bool, LibError> {
    let hash = format!("clock-behind:{holder}");
    let noted = facade
        .find(LINE)?
        .eq("lineHash", Value::string(&hash))
        .disable_authz()
        .one()?;
    if noted.is_some() {
        return Ok(false);
    }
    let mut row = facade.make_value(LINE)?;
    row.set("lineHash", Value::string(&hash));
    row.set("chatAddressId", Value::string(holder));
    row.set("chatBridgeId", Value::string(bridge_id));
    row.set("acceptedDate", stamp(now));
    row.set("expireDate", stamp(now + 86_400_000));
    row.create(facade)?;
    Ok(true)
}

/// The seen hashes of `address_id` past their time go, but for those at its last accepted timestamp: a line sent again
/// with that timestamp is still seen, however late (the timestamp rule lets an equal one through).
fn forget_seen(facade: &EntityFacade, address_id: &str, last_stamp: Option<i64>, now: i64) -> Result<(), LibError> {
    let expired = facade
        .find(LINE)?
        .eq("chatAddressId", Value::string(address_id))
        .condition(Condition::less("expireDate", stamp(now)))
        .disable_authz()
        .list()?;
    for row in expired.values() {
        if last_stamp.is_some() && int_of(row, "senderStamp") == last_stamp {
            continue;
        }
        facade
            .find(LINE)?
            .eq("lineHash", Value::string(text_of(row, "lineHash").unwrap_or_default()))
            .disable_authz()
            .delete_all()?;
    }
    Ok(())
}

/// Whether the adapter of `bridge_id` verifies its senders now (`Capabilities::sender_verified`: a serial radio, a
/// loopback TCP one, or a network an administrator trusts): the link a line came through, §4.6 item 7.
#[must_use]
pub fn link_trusted(facade: &EntityFacade, bridge_id: &str) -> bool {
    let Some(factory) = super::chat_bridge::current_factory() else {
        return false;
    };
    super::chat_bridge::capabilities_of(&factory, facade, bridge_id)
        .ok()
        .flatten()
        .is_some_and(|caps| caps.sender_verified)
}

/// An accepted line as the node reads it ([`line_of`]).
#[derive(Clone, Debug)]
pub struct LineRef {
    pub line_hash: String,
    pub address: Address,
}

/// The line the adapter accepted and posted under `external_event_id` through `bridge_id`, from an address of
/// `user_id`: None for a line no adapter accepted (any other bridge's), or an address of another user.
///
/// # Errors
///
/// When the rows cannot be read.
pub fn line_of(
    facade: &EntityFacade,
    bridge_id: &str,
    external_event_id: &str,
    user_id: &str,
) -> Result<Option<LineRef>, LibError> {
    let rows = facade
        .find(LINE)?
        .eq("chatBridgeId", Value::string(bridge_id))
        .eq("externalEventId", Value::string(external_event_id))
        .disable_authz()
        .list()?;
    let Some(row) = rows.values().first() else {
        return Ok(None);
    };
    let address_id = text_of(row, "chatAddressId").unwrap_or_default();
    let address = load_address(facade, &address_id)?.filter(|address| address.active && address.user_id == user_id);
    Ok(address.map(|address| LineRef {
        line_hash: text_of(row, "lineHash").unwrap_or_default(),
        address,
    }))
}

/// The message of `room_id` an accepted line (its `MeshAdminLine`) was posted as.
fn event_of_line(facade: &EntityFacade, line: &EntityValue, room_id: &str) -> Result<Option<i64>, LibError> {
    let (Some(bridge_id), Some(event_id)) = (text_of(line, "chatBridgeId"), text_of(line, "externalEventId")) else {
        return Ok(None);
    };
    let rows = facade
        .find("moqui.chat.ChatEventExternal")?
        .eq("chatBridgeId", Value::string(bridge_id))
        .eq("externalEventId", Value::string(event_id))
        .eq("chatRoomId", Value::string(room_id))
        .limit(1)
        .disable_authz()
        .list()?;
    Ok(rows.values().first().and_then(|row| int_of(row, "eventSeq")))
}

/// Keep the `assist` run a line started, so its approvals come back to the address as confirmations.
pub fn note_run(facade: &EntityFacade, line_hash: &str, run_id: &str) {
    let noted = facade.find(LINE).and_then(|find| {
        find.eq("lineHash", Value::string(line_hash))
            .disable_authz()
            .update_all(vec![("agentRunId".to_string(), Value::string(run_id))])
    });
    if let Err(error) = noted {
        tracing::error!("mesh admin: the run {run_id} of a line was not kept: {error}");
    }
}

// ---- the gate's facts ----

/// The facts of the gate for a line from `user_id` through a bridge whose adapter verified it (`verified`), with the
/// accepted line, if any.
#[must_use]
pub fn gate_facts(
    factory: &ExecutionContextFactory,
    facade: &EntityFacade,
    user_id: &str,
    verified: bool,
    line: Option<&LineRef>,
    confirmed: bool,
    now: i64,
) -> GateFacts {
    let permitted = |permission: &str| crate::user::user_has_permission(user_id, permission).unwrap_or(false);
    let session_open = line.is_some_and(|line| {
        open_session(facade, &line.address.chat_address_id, now)
            .ok()
            .flatten()
            .is_some_and(|session| session.user_id == user_id)
    });
    GateFacts {
        level: level(factory),
        mesh_admin: permitted(MESH_ADMIN),
        ssh_shell: permitted("SSH_SHELL"),
        address_admin_on: line.is_some_and(|line| line.address.admin_on(now)),
        session_open,
        confirmed,
        line_accepted: line.is_some(),
        verified_direct: verified,
    }
}

// ---- confirmations (5) ----

/// A waiting confirmation, when taken.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Confirm {
    pub confirm_id: String,
    pub kind: String,
    pub line_text: String,
    pub approval_id: String,
    pub session_id: String,
}

/// What [`take_confirm`] found for a number.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Taken {
    /// Nothing waits for this address in the room: the line is no confirmation.
    NothingWaiting,
    /// Something waits, under another number: refused (and the waiting ones settled).
    Wrong,
    /// Its time passed, or its session ended.
    Lapsed,
    Found(Confirm),
}

/// Ask `address` to confirm: a new four-digit number for `kind` (`command`, with the line to run; `approval`, with the
/// approval), waiting `chat/mesh@confirm-seconds`. The number.
///
/// # Errors
///
/// When the row cannot be written.
#[allow(clippy::too_many_arguments)]
pub fn new_confirm(
    factory: &ExecutionContextFactory,
    facade: &EntityFacade,
    address: &Address,
    room_id: &str,
    session_id: Option<&str>,
    kind: &str,
    line_text: &str,
    summary: &str,
    approval_id: Option<&str>,
    now: i64,
) -> Result<String, LibError> {
    let mut random = [0_u8; 2];
    getrandom::fill(&mut random).map_err(|error| LibError::new(format!("no randomness: {error}")))?;
    let number = 1000 + u16::from_be_bytes(random) % 9000;
    let number = number.to_string();
    let mut row = facade.make_value(CONFIRM)?;
    row.set("meshAdminConfirmId", Value::string(crate::user::random_string(22)?));
    row.set("chatAddressId", Value::string(&address.chat_address_id));
    row.set("userId", Value::string(&address.user_id));
    row.set("chatRoomId", Value::string(room_id));
    if let Some(session_id) = session_id {
        row.set("meshAdminSessionId", Value::string(session_id));
    }
    row.set("confirmNum", Value::string(&number));
    row.set("kind", Value::string(kind));
    row.set("lineText", Value::string(line_text));
    row.set("summaryText", Value::string(summary));
    if let Some(approval_id) = approval_id {
        row.set("agentApprovalId", Value::string(approval_id));
    }
    row.set("createdDate", stamp(now));
    row.set("expireDate", stamp(now + confirm_seconds(factory) * 1000));
    row.create(facade)?;
    audit(facade, address, "mesh-command", &format!("confirm asked: {summary}"), 0);
    Ok(number)
}

fn waiting(facade: &EntityFacade, address_id: &str) -> Result<Vec<EntityValue>, LibError> {
    let rows = facade
        .find(CONFIRM)?
        .eq("chatAddressId", Value::string(address_id))
        .condition(Condition::is_null("settledDate"))
        .disable_authz()
        .list()?;
    Ok(rows.values().to_vec())
}

/// Settle a confirmation that waits: true when this call did, false when another had (or it failed, which is logged).
fn settle(facade: &EntityFacade, confirm_id: &str, outcome: &str, now: i64) -> bool {
    let settled = facade.find(CONFIRM).and_then(|find| {
        find.eq("meshAdminConfirmId", Value::string(confirm_id))
            .condition(Condition::is_null("settledDate"))
            .disable_authz()
            .update_all(vec![
                ("settledDate".to_string(), stamp(now)),
                ("outcome".to_string(), Value::string(outcome)),
                ("lineText".to_string(), Value::Null),
            ])
    });
    settled
        .inspect_err(|error| tracing::error!("mesh admin: confirmation {confirm_id} was not settled: {error}"))
        .is_ok_and(|count| count > 0)
}

fn settle_confirms(facade: &EntityFacade, address_id: &str, outcome: &str, now: i64) {
    match waiting(facade, address_id) {
        Ok(rows) => {
            for row in rows {
                settle(
                    facade,
                    &text_of(&row, "meshAdminConfirmId").unwrap_or_default(),
                    outcome,
                    now,
                );
            }
        }
        Err(error) => tracing::error!("mesh admin: the confirmations of {address_id} were not read: {error}"),
    }
}

/// Whether a confirmation waits for `address_id` now (the adapter routes a bare `<n>` to the node's room then).
///
/// # Errors
///
/// When the rows cannot be read.
pub fn confirm_waiting(facade: &EntityFacade, address_id: &str, now: i64) -> Result<bool, LibError> {
    Ok(waiting(facade, address_id)?
        .iter()
        .any(|row| millis_of(row, "expireDate").is_some_and(|expire| expire > now)))
}

/// Take the confirmation `number` of `address` in `room_id`: [`Taken::Found`] (settled `outcome` by the caller) when it
/// waits and its time and, for one asked in a session, its session have not ended. A wrong number settles every one
/// waiting (`wrong`).
///
/// # Errors
///
/// When the rows cannot be read.
pub fn take_confirm(
    facade: &EntityFacade,
    address: &Address,
    room_id: &str,
    number: &str,
    now: i64,
) -> Result<Taken, LibError> {
    let rows: Vec<EntityValue> = waiting(facade, &address.chat_address_id)?
        .into_iter()
        .filter(|row| text_of(row, "chatRoomId").as_deref() == Some(room_id))
        .collect();
    if rows.is_empty() {
        return Ok(Taken::NothingWaiting);
    }
    let Some(row) = rows
        .iter()
        .find(|row| text_of(row, "confirmNum").as_deref() == Some(number))
    else {
        for row in &rows {
            settle(
                facade,
                &text_of(row, "meshAdminConfirmId").unwrap_or_default(),
                "wrong",
                now,
            );
        }
        return Ok(Taken::Wrong);
    };
    let confirm_id = text_of(row, "meshAdminConfirmId").unwrap_or_default();
    let session_id = text_of(row, "meshAdminSessionId").unwrap_or_default();
    let in_time = millis_of(row, "expireDate").is_some_and(|expire| expire > now);
    let session_good = session_id.is_empty()
        || open_session(facade, &address.chat_address_id, now)?.is_some_and(|session| session.session_id == session_id);
    if !in_time || !session_good {
        settle(facade, &confirm_id, "lapsed", now);
        return Ok(Taken::Lapsed);
    }
    Ok(Taken::Found(Confirm {
        confirm_id,
        kind: text_of(row, "kind").unwrap_or_default(),
        line_text: text_of(row, "lineText").unwrap_or_default(),
        approval_id: text_of(row, "agentApprovalId").unwrap_or_default(),
        session_id,
    }))
}

/// Settle a confirmation taken ([`take_confirm`]) with `outcome` (ran, approved, denied, refused). True when it still
/// waited: of two answers to it at once, as one heard by two radios, only one gets true, and only that one runs it.
pub fn settle_confirm(facade: &EntityFacade, confirm_id: &str, outcome: &str) -> bool {
    settle(facade, confirm_id, outcome, now_millis())
}

/// A failure of the line's address (a wrong confirmation number), as the replay checks count one.
pub fn count_failure(facade: &EntityFacade, address: &Address, why: &str) {
    fail(facade, address, why, now_millis());
}

/// An approval an `assist` run asked for: when the run came from a line of an address with an open session, the node
/// asks that address `confirm <n>: <summary>` in the room (the summary cut to fit a radio's message), and the
/// approval is decided from the mesh by the number within the confirmation's time; silence leaves it waiting for the
/// web. True when asked.
pub fn approval_requested(
    facade: &EntityFacade,
    room_id: &str,
    run_id: &str,
    approval_id: &str,
    summary: &str,
) -> bool {
    let asked = (|| -> Result<bool, LibError> {
        let Some(factory) = super::chat_bridge::current_factory() else {
            return Ok(false);
        };
        let rows = facade
            .find(LINE)?
            .eq("agentRunId", Value::string(run_id))
            .disable_authz()
            .list()?;
        let Some(line) = rows.values().first() else {
            return Ok(false);
        };
        let now = now_millis();
        let address_id = text_of(line, "chatAddressId").unwrap_or_default();
        let Some(address) = load_address(facade, &address_id)?.filter(|address| address.admin_on(now)) else {
            return Ok(false);
        };
        let Some(session) = open_session(facade, &address_id, now)? else {
            return Ok(false);
        };
        if !super::chat_command::is_node_room(facade, room_id)? {
            return Ok(false);
        }
        let shown: String = summary.chars().filter(|c| !c.is_control()).take(120).collect();
        let number = new_confirm(
            &factory,
            facade,
            &address,
            room_id,
            Some(&session.session_id),
            "approval",
            "",
            &shown,
            Some(approval_id),
            now,
        )?;
        let asked_by = event_of_line(facade, line, room_id)?;
        super::chat_command::post_node_line(room_id, &format!("confirm {number}: {shown}"), asked_by)
            .map_err(LibError::new)?;
        Ok(true)
    })();
    asked.unwrap_or_else(|error| {
        tracing::error!("mesh admin: approval {approval_id} was not asked over the mesh: {error}");
        false
    })
}

// ---- unlock, lock, where (the adapter's lines) ----

/// `unlock <code>` or `unlock` alone from `address`: a session of that address alone, for
/// `chat/mesh@admin-session-minutes`, when the instance is `admin`, the user holds `MESH_ADMIN`, admin is on for the
/// address, and the code is one of the user's second factor's (`validate#UserAuthcFactorCode`, which takes it: a
/// single-use code ends, a TOTP step is used) or, with no code, the user has the trusted mark and the line's order is
/// known (`ordered`: the sender's own time, or a command key's counter). A wrong code is a
/// failure. Told to the user's devices and the administrators. The answer to send.
fn unlock(
    factory: &ExecutionContextFactory,
    facade: &EntityFacade,
    address: &Address,
    code: Option<&str>,
    ordered: bool,
    now: i64,
) -> String {
    let refuse = |why: &str| {
        audit(facade, address, "mesh-session", &format!("unlock refused: {why}"), 2);
        REFUSED.to_string()
    };
    if level(factory) < Level::Admin {
        return refuse("chat/mesh@admin-commands is not admin");
    }
    if !crate::user::user_has_permission(&address.user_id, MESH_ADMIN).unwrap_or(false) {
        return refuse("a user without MESH_ADMIN");
    }
    if !address.admin_on(now) {
        return refuse("admin is not on for the address");
    }
    let username = username_of(facade, &address.user_id);
    if !crate::user::account_may_sign_in(&username).unwrap_or(false) {
        return refuse("an account that may not sign in");
    }
    let method = match code {
        Some(code) => {
            let parameters = BTreeMap::from([
                ("userId".to_string(), Value::string(&address.user_id)),
                ("code".to_string(), Value::string(code)),
                ("countFailure".to_string(), Value::Bool(false)),
            ]);
            let mark = ExecutionContext::with_current(|ec| ec.message().error_mark());
            let out = crate::service::sync("org.moqui.impl.UserServices.validate#UserAuthcFactorCode", &parameters);
            if let Some(mark) = mark {
                let _ = ExecutionContext::with_current(|ec| ec.message().take_errors_since(mark));
            }
            let verified = matches!(
                out.as_ref().ok().and_then(|out| out.get("verified")),
                Some(Value::Bool(true))
            );
            if !verified {
                fail(facade, address, "unlock with a wrong code", now);
                return REFUSED.to_string();
            }
            "code"
        }
        // told to whoever may unlock at all, whether marked trusted or not
        None if !ordered => {
            end_sessions(facade, address, "refused", now);
            let _ = refuse("unlock with no code, on a network whose messages carry no time");
            return UNLOCK_NEEDS_CODE.to_string();
        }
        None => match trust_of(facade, &address.user_id, now) {
            Ok(Some(_)) => "trusted",
            Ok(None) => {
                end_sessions(facade, address, "refused", now);
                return refuse("unlock with no code, and no trusted mark");
            }
            Err(error) => {
                tracing::error!(
                    "mesh admin: the trusted mark of {} was not read: {error}",
                    address.user_id
                );
                return refuse("the trusted mark could not be read");
            }
        },
    };
    end_sessions(facade, address, "replaced", now);
    let minutes = session_minutes(factory);
    let opened = (|| -> Result<(), LibError> {
        let mut row = facade.make_value(SESSION)?;
        row.set("meshAdminSessionId", Value::string(crate::user::random_string(22)?));
        row.set("chatAddressId", Value::string(&address.chat_address_id));
        row.set("userId", Value::string(&address.user_id));
        row.set("unlockMethod", Value::string(method));
        row.set("openedDate", stamp(now));
        row.set("expireDate", stamp(now + minutes * 60_000));
        row.create(facade)?;
        update_address(
            facade,
            &address.chat_address_id,
            vec![("failureCount", Value::I64(0)), ("nextAttemptDate", Value::Null)],
        )
    })();
    if let Err(error) = opened {
        tracing::error!(
            "mesh admin: a session of address {} was not opened: {error}",
            address.chat_address_id
        );
        return refuse("the session could not be kept");
    }
    audit(facade, address, "mesh-session", &format!("unlock ({method})"), 0);
    notify(
        UNLOCK_TOPIC,
        Some(&address.user_id),
        &format!(
            "Admin commands were unlocked for {username} from radio {}, for {minutes} minutes",
            address.name()
        ),
    );
    format!("Unlocked for {minutes} min. lock ends it; lock all turns admin off for all your radios.")
}

/// The answer to `where` (plans/archive/Chat-Mesh.md §4.8): the server's local addresses and port, as the apps' LAN
/// path publishes them (`client_lan`), a few dozen bytes; the app checks its pin when it connects.
#[must_use]
pub fn where_text(factory: &ExecutionContextFactory) -> String {
    match super::client_lan::published(factory) {
        Some((_, addresses)) if !addresses.is_empty() => format!("Here: {}", addresses.join(", ")),
        _ => "No local address is published here.".to_string(),
    }
}

// ---- the adapter's services ----

type Parameters = BTreeMap<String, Value>;
type Out = Result<BTreeMap<String, Value>, LibError>;

fn out<const N: usize>(pairs: [(&str, Value); N]) -> BTreeMap<String, Value> {
    pairs.into_iter().map(|(key, value)| (key.to_string(), value)).collect()
}

fn add_error(text: impl Into<String>) {
    let text = text.into();
    ExecutionContext::with_current(|ec| ec.message().add_error(text));
}

fn factory_now() -> Option<std::sync::Arc<ExecutionContextFactory>> {
    super::chat_bridge::current_factory()
}

/// `accept#Line` (the adapter): the replay checks of a line (`text`, as it came, with its sender timestamp
/// `senderStamp` in seconds, else its packet's id `packetId`) from the registered address of key `externalKey`; with
/// `externalEventId`, the accepted line is kept under the event id it is then posted as. With `followOnly` the checks of
/// a line that changes what the radio follows ([`accept_follow`]), from a key linked to no one too. Out: outcome (accepted with
/// `text`, the suffix taken off; dropped; refused; clockAhead, clockBehind or noMark with the answer), chatAddressId.
fn accept_line(parameters: &Parameters, facade: &EntityFacade) -> Out {
    let (Some(key), Some(raw)) = (
        param(parameters, "externalKey"),
        parameters.get("text").map(to_plain_string),
    ) else {
        add_error("accept#Line needs externalKey and text");
        return Ok(BTreeMap::new());
    };
    let now = now_millis();
    let bridge_id = param(parameters, "chatBridgeId").unwrap_or_default();
    let address = address_of_key(facade, &key, &bridge_id)?;
    let sent = Sent::of(parameters, now);
    let is_follow = matches!(parameters.get("followOnly"), Some(Value::Bool(true)));
    let accepted = match &address {
        address if is_follow => accept_follow(facade, address.as_ref(), &key, &bridge_id, sent, &raw, now)?,
        Some(address) => {
            let event_id = param(parameters, "externalEventId");
            accept(
                facade,
                address,
                &bridge_id,
                sent,
                &raw,
                event_id.as_deref(),
                Mode::Command,
                now,
            )?
        }
        None => return Ok(out([("outcome", Value::string("refused"))])),
    };
    Ok(match accepted {
        Accepted::Line { line_hash, text } => out([
            ("outcome", Value::string("accepted")),
            ("text", Value::string(text)),
            ("lineHash", Value::string(line_hash)),
            (
                "chatAddressId",
                address.map_or(Value::Null, |address| Value::string(&address.chat_address_id)),
            ),
        ]),
        Accepted::Dropped(_) => out([("outcome", Value::string("dropped"))]),
        Accepted::Refused(_) => out([("outcome", Value::string("refused"))]),
        Accepted::ClockAhead => out([
            ("outcome", Value::string("clockAhead")),
            ("text", Value::string(CLOCK_AHEAD)),
        ]),
        Accepted::ClockBehind => out([
            ("outcome", Value::string("clockBehind")),
            ("text", Value::string(CLOCK_BEHIND)),
        ]),
        Accepted::NoMark => out([("outcome", Value::string("noMark")), ("text", Value::string(NO_MARK))]),
    })
}

/// `unlock#Session` (the adapter): `unlock [code]` from the address of key `externalKey`, its line accepted first,
/// with the sender timestamp `senderStamp` when its message carried one. Out: `text`, the answer.
fn unlock_session(parameters: &Parameters, facade: &EntityFacade) -> Out {
    let (Some(key), Some(factory)) = (param(parameters, "externalKey"), factory_now()) else {
        return Ok(out([("text", Value::string(REFUSED))]));
    };
    let Some(address) = address_of_key(facade, &key, &param(parameters, "chatBridgeId").unwrap_or_default())? else {
        return Ok(out([("text", Value::string(REFUSED))]));
    };
    // through the radio the line came by, whose link must be trusted (§4.6 item 7)
    if !link_trusted(facade, &param(parameters, "chatBridgeId").unwrap_or_default()) {
        audit(
            facade,
            &address,
            "mesh-session",
            "unlock refused: not a trusted link to the radio",
            2,
        );
        return Ok(out([("text", Value::string(REFUSED))]));
    }
    let code = param(parameters, "code");
    // the order of the address's lines: the sender's time, or the counter of the command key the line was accepted by
    let ordered = param(parameters, "senderStamp").is_some() || matches!(address.key, Key::Good(_));
    let text = unlock(&factory, facade, &address, code.as_deref(), ordered, now_millis());
    Ok(out([("text", Value::string(text))]))
}

/// `lock#Session` (the adapter): `lock` (this address's session) or `lock all` (`all`: every session of the user and
/// admin off for all their addresses), taken from a registered address whatever its state, since it only takes access
/// away. Out: `text`.
fn lock_session(parameters: &Parameters, facade: &EntityFacade) -> Out {
    let Some(key) = param(parameters, "externalKey") else {
        return Ok(out([("text", Value::string(REFUSED))]));
    };
    let Some(address) = address_of_key(facade, &key, &param(parameters, "chatBridgeId").unwrap_or_default())? else {
        return Ok(out([("text", Value::string(REFUSED))]));
    };
    let now = now_millis();
    // a trusted link, a line not seen before and not older than the last; else dropped with no answer, never counted
    let bridge_id = param(parameters, "chatBridgeId").unwrap_or_default();
    let raw = parameters.get("text").map(to_plain_string).unwrap_or_default();
    let sent = Sent::of(parameters, now);
    match accept(facade, &address, &bridge_id, sent, &raw, None, Mode::Lock, now)? {
        Accepted::Line { .. } => {}
        Accepted::ClockAhead => return Ok(out([("text", Value::string(CLOCK_AHEAD))])),
        Accepted::Dropped(_) | Accepted::Refused(_) | Accepted::ClockBehind | Accepted::NoMark => {
            return Ok(out([("text", Value::string(""))]))
        }
    }
    let all =
        matches!(parameters.get("all"), Some(Value::Bool(true))) || param(parameters, "all").as_deref() == Some("true");
    if all {
        let count = lock_all(facade, &address.user_id, "the user's radio", now)?;
        notify(
            UNLOCK_TOPIC,
            Some(&address.user_id),
            &format!(
                "lock all from radio {} of {}: admin over the mesh is off for {count} radio(s)",
                address.name(),
                username_of(facade, &address.user_id)
            ),
        );
        return Ok(out([(
            "text",
            Value::string("Locked: admin is off for all your radios until you turn it on again in Settings."),
        )]));
    }
    end_sessions(facade, &address, "lock", now);
    Ok(out([("text", Value::string("Locked."))]))
}

/// `get#Where` (the adapter): `where` from the address of key `externalKey` (any linked address of an open account,
/// its line accepted first). Out: `text`.
fn get_where(parameters: &Parameters, facade: &EntityFacade) -> Out {
    let (Some(key), Some(factory)) = (param(parameters, "externalKey"), factory_now()) else {
        return Ok(out([("text", Value::string(REFUSED))]));
    };
    let Some(address) = address_of_key(facade, &key, &param(parameters, "chatBridgeId").unwrap_or_default())? else {
        return Ok(out([("text", Value::string(REFUSED))]));
    };
    if !link_trusted(facade, &param(parameters, "chatBridgeId").unwrap_or_default()) {
        audit(
            facade,
            &address,
            "mesh-command",
            "where refused: not a trusted link to the radio",
            2,
        );
        return Ok(out([("text", Value::string(REFUSED))]));
    }
    audit(facade, &address, "mesh-command", "where", 0);
    Ok(out([("text", Value::string(where_text(&factory)))]))
}

/// `check#ConfirmPending` (the adapter): whether a confirmation waits for the address of key `externalKey`. Out:
/// `waiting`.
fn check_confirm_pending(parameters: &Parameters, facade: &EntityFacade) -> Out {
    let waiting = match param(parameters, "externalKey") {
        Some(key) => match address_of_key(facade, &key, &param(parameters, "chatBridgeId").unwrap_or_default())? {
            Some(address) => confirm_waiting(facade, &address.chat_address_id, now_millis())?,
            None => false,
        },
        None => false,
    };
    Ok(out([("waiting", Value::Bool(waiting))]))
}

// ---- the user's own and the administration ----

/// Whether a request may change the mesh admin switches: a signed-in user's own request over IP, never an agent's run,
/// never a command over a mesh ([`mesh_origin`]) and never internal code with no request (a chat line, a job), so
/// nothing over a mesh changes them.
fn over_ip() -> bool {
    let agent = ExecutionContext::with_current(|ec| ec.agent_origin().is_some()).unwrap_or(true);
    !agent && mesh_origin().is_none() && crate::web::current_request().is_some()
}

/// The mesh admin session the current context runs a command over a mesh under, if any
/// ([`ExecutionContext::mesh_origin`]).
#[must_use]
pub fn mesh_origin() -> Option<String> {
    ExecutionContext::with_current(ExecutionContext::mesh_origin).flatten()
}

/// Whether a command over a mesh may not write `entity_name`, whatever its authorization (plans/archive/Chat-Mesh.md
/// §4.6 "Not offered"): every entity of `use="configuration"` (what the server is set to do: its screens' and
/// templates' settings, ETL mappings, report definitions, the agents and their triggers, tools and policies, the jobs'
/// and listeners' settings), and the entities of [`GUARDED_ENTITIES`], by name, of any other use (credentials,
/// sessions, authorization and access grants, the mesh admin's own rows, work that runs later, code and script
/// holders), or that its definition closes to generic access. The entity layer refuses them under [`mesh_origin`], but
/// for the framework's own bookkeeping of the entities it names ([`FrameworkWrites`]). Ordinary business data (an
/// order's status, a party) is written as the user may; within an unlocked session the command line otherwise has the
/// user's full authority, for emergency administration.
#[must_use]
pub fn guarded_write(entity_name: &str) -> bool {
    let simple = entity_name.rsplit('.').next().unwrap_or(entity_name);
    if framework_writing(simple) {
        return false;
    }
    if GUARDED_ENTITIES.contains(&simple) {
        return true;
    }
    // the entity's use; an entity this facade does not know is refused, never let through
    let facade = ExecutionContext::with_current(|ec| ec.factory().entity()).flatten();
    facade
        .and_then(|facade| {
            facade
                .with_entity(entity_name, |entity, _, _| {
                    Ok(entity.entity_use == "configuration"
                        || entity.generic_access == Some(moqui_db::model::GenericUse::Closed))
                })
                .ok()
        })
        .unwrap_or(true)
}

/// The entities of [`GUARDED_ENTITIES`] whose rows let someone in, an invitation, a link, a share or a grant: a command
/// over a mesh ends one ([`only_ends`]), as when a relationship ends and the contact's access with it.
const LET_IN: &[&str] = &[
    "ChatInviteLink",
    "CallLink",
    "UserInvitation",
    "HouseholdInvitation",
    "PublicSiteInvitation",
    "ExternalAccessContact",
    "ResourceDriveMember",
    "ResourceShare",
    "TerminalSessionShare",
    "CalendarShare",
    "ContactBookShare",
];

/// Whether an update of `entity_name` may be one that only ends a row ([`only_ends`]).
pub(crate) fn ends_by_update(entity_name: &str) -> bool {
    LET_IN.contains(&entity_name.rsplit('.').next().unwrap_or(entity_name))
}

/// Whether an update that makes `changes` only ends or revokes an invitation, a link, a share or a grant: its end is set
/// or comes sooner, it is marked as revoked, or it goes to the trash with its file (`ResourceShare.trashId`) or comes back
/// from there. One that changes anything else, an end put later or taken off among it, is
/// refused as any other write of the entity ([`guarded_write`]).
pub(crate) fn only_ends(entity_name: &str, changes: &[moqui_entity::hooks::FieldChange<'_>]) -> bool {
    let millis = crate::user::value_millis;
    ends_by_update(entity_name)
        && changes
            .iter()
            .any(|(field, ..)| matches!(*field, "thruDate" | "expireDate" | "revokedDate" | "trashId"))
        && changes.iter().all(|(field, old, new)| match *field {
            "thruDate" | "expireDate" => millis(new).is_some_and(|end| old.is_null() || millis(old) > Some(end)),
            "revokedDate" => old.is_null() && !new.is_null(),
            "revokedByUserId" => old.is_null(),
            "trashId" => old.is_null() != new.is_null(),
            "statusId" => to_plain_string(new).ends_with("Revoked"),
            _ => false,
        })
}

/// The entities of [`guarded_write`] by name, of any use but `configuration` (refused by their use):
///
/// - the mesh: a registered address's switches, key and replay state, its link codes, the trusted mark, the sessions,
///   lines, confirmations and marked runs (no linking, end date or key taken off over a mesh), and a radio (its host and
///   trusted network);
/// - an account's sign-in and credentials: the account, second factors, login keys and tokens, app passwords and codes,
///   SSH keys, password history, device credentials and pairing codes (the apps' and an edge node's), delegated sessions
///   and SSO hand-offs, an MCP client's user token, XMPP FAST tokens, a mailbox's OAuth tokens, a SIP device's
///   verifier, and the chat devices and keys that read a user's end-to-end encrypted rooms;
/// - who holds what: groups and their members and permissions, permissions, capability bundles, artifact groups,
///   grants and filters, entity filters, the terminal's OS accounts, and the sign-in providers and their role maps;
/// - who is let in: chat invite and call links, the applications' invitations of staff and of outside contacts and the
///   contacts' grants, a household's invitations, its people and what each may do there, a terminal session's, a calendar's
///   and a contact book's shares, an edge node's and a managed instance's pairing, and the leave for an outside pipeline
///   run. An update that only ends an invitation, a link, a share or a grant goes, and one that moves a share to the
///   trash or back with its file ([`only_ends`]);
/// - the keyring and sealed values, and a vault's members, machine access and keys;
/// - work that runs later as its user: service jobs, their parameters and users, the tx rules' outbox, a scheduled chat
///   message (refused, so none starts a run unmarked) (the framework's own queueing writes the job rows with the mark
///   kept, [`FrameworkWrites`]);
/// - what holds code or scripts: a wiki space (`allowScriptPages`), the database resources (files written only through
///   the resource facade, which checks their names), instance preferences (Agent Code's policies among them), git
///   branch rules, pipeline schedules and webhooks, report definition versions, email rules and system message hooks;
/// - the nontransactional entities that grant access or run later: drives, their members, shares and declined shares, wiki space users,
///   git repositories and their mirrors and leases, CI environments, runner pools, runners and secrets, deployments,
///   external data sources (credentials), a managed instance's actions and its recovery and sealed shares, and a
///   deployed component's attestation and history.
///
/// This is every write, a service's own among them, so it is not every entity the generic tools leave to its services
/// (`sensitive::is_write_refused`, which those tools ask over a mesh too): an agent's run and its approvals, a chat
/// room's members, a log, and the link or grant that an order, an invoice or a closed case makes are written as the
/// user's work goes on. Left out on purpose, as ordinary work writes them: `AgentApproval`, `ExternalAccessCapability`,
/// `PublicAccessGrant`, `LocationShare`, `VerifiedAddress` and `StoreDownloadGrant`.
pub const GUARDED_ENTITIES: &[&str] = &[
    // the mesh
    "ChatAddress",
    "ChatAddressLinkCode",
    "MeshAdminTrust",
    "MeshAdminSession",
    "MeshAdminLine",
    "MeshAdminConfirm",
    "MeshAdminRun",
    "MeshRadio",
    // its running state (D4), guarded with it: what the node holding it writes is its own, not a mesh command's
    "MeshRadioState",
    // sign-in and credentials
    "UserAccount",
    "UserAuthcFactor",
    "FactorRecovery",
    "UserLoginKey",
    // a device key's use (D4), guarded with its key
    "UserLoginKeyUse",
    "UserAppPassword",
    "UserAppCode",
    "UserSshKey",
    "UserPasswordHistory",
    "UserResetPassword",
    "DeviceCredential",
    "ClientPairingCode",
    "EdgePairingCode",
    "DelegatedSession",
    "SsoHandoff",
    "AgentMcpUserToken",
    "XmppFastToken",
    "EmailServerAccessToken",
    "SipDeviceVerifier",
    "ChatDevice",
    "ChatDeviceKey",
    "ChatCrossSigningKey",
    "ChatKeyBackup",
    "LlmApiClient",
    "LlmApiClientAgent",
    "AgentMcpOAuthClient",
    "AgentMcpOAuthGrant",
    // links and shares that let someone in, and the bridges that carry chat out (agent-code's AgentGuestShare returns
    // here from plans/agent-code/AgentCodeEntities.design.xml with its code)
    "ChatInviteLink",
    "CallLink",
    "ChatBridge",
    // an invitation of the applications and what it gives (mr-mantle's): an account's groups, a site's portal
    "UserInvitation",
    "UserInvitationGroup",
    "PublicSiteInvitation",
    // a household's invitations, its people, their apps and what each may do there (mr-mantle's)
    "HouseholdInvitation",
    "HouseholdInvitationShare",
    "HouseholdMember",
    "HouseholdMemberApp",
    "OrganizationPermission",
    "ExternalAccessContact",
    // a terminal session, a calendar and a contact book shared (mr-mantle's the last two), and the pairing of an edge
    // node and of a managed instance
    "TerminalSessionShare",
    "CalendarShare",
    "ContactBookShare",
    "EdgeClient",
    "AppInstancePairing",
    // the leave for an outside pipeline run
    "SmithyRunApproval",
    // nontransactional, granting access or running later
    "ResourceDrive",
    // a directory of the server given for a drive
    "ResourceDiskRoot",
    "ResourceDriveMember",
    "ResourceShare",
    "ResourceShareDecline",
    "WikiSpaceUser",
    "GitRepository",
    // its state (D4), guarded with it: what pushes, fetches and collections leave
    "GitRepositoryState",
    "GitRepositoryMirror",
    // what it lists is fetched from other servers, onto this one's disk
    "GitMirrorSet",
    "GitMirrorSetRepository",
    "NamedLock",
    "GitCiEnvironment",
    "GitRunnerPool",
    "GitRunner",
    "GitCiSecret",
    // a secret's last use (D4), guarded with it
    "GitCiSecretUse",
    "GitDeployment",
    "DataSource",
    "InstanceAction",
    "InstanceRecoveryShare",
    "InstanceSealedShare",
    "DeployedComponentAttestation",
    "DeployedComponentHistory",
    // who holds what
    "UserGroup",
    "UserGroupMember",
    "UserGroupPermission",
    "UserPermission",
    "CapabilityBundle",
    "CapabilityBundleArtifact",
    // its filter sets (D2), guarded with it
    "CapabilityBundleArtifactFilter",
    "CapabilityBundlePermission",
    "ArtifactAuthz",
    "ArtifactAuthzFilter",
    "ArtifactGroup",
    "ArtifactGroupMember",
    "EntityFilter",
    "EntityFilterSet",
    "TerminalOsAccount",
    "AuthFlow",
    "AuthFlowRoleMap",
    "AuthFlowFieldMap",
    "OauthFlow",
    "OidcFlow",
    "SamlFlow",
    // the keyring and the vaults
    "SecretKeyring",
    "SecretKeyringAck",
    "SecretValue",
    "VaultMember",
    "VaultMachineAccess",
    "VaultPersonalKey",
    "VaultRecoveryKey",
    "VaultRecoveryHolder",
    // work that runs later
    "ServiceJob",
    "ServiceJobParameter",
    "ServiceJobUser",
    "ServiceOutbox",
    "ChatScheduledMessage",
    // what holds code or scripts
    "WikiSpace",
    "DbResource",
    "DbResourceFile",
    // instance preferences, Agent Code's policies among them (M4, #23)
    "InstancePreference",
    "GitBranchRule",
    "GitPipelineSchedule",
    "GitWebhook",
    // a webhook's last delivery (D4), guarded with it
    "GitWebhookState",
    "ReportDefinitionVersion",
    "EmailRule",
    "EmailRuleCondition",
    "EmailRuleAction",
    "SystemMessageHook",
];

/// The job and outbox entities the framework's own queueing writes under the mark ([`FrameworkWrites`]).
pub const QUEUE_ENTITIES: &[&str] = &["ServiceJob", "ServiceJobParameter", "ServiceJobUser", "ServiceOutbox"];
/// The database resource entities the resource facade writes under the mark, once it checked the file's name.
pub const RESOURCE_ENTITIES: &[&str] = &["DbResource", "DbResourceFile"];
/// The mark of an agent run, which only the run's start writes.
pub const RUN_MARK_ENTITIES: &[&str] = &["MeshAdminRun"];

thread_local! {
    /// The entities the framework's own writes in progress on this thread may write under the mark ([`FrameworkWrites`]).
    static FRAMEWORK_WRITES: std::cell::RefCell<Vec<&'static [&'static str]>> = const { std::cell::RefCell::new(Vec::new()) };
}

/// The framework's own bookkeeping of guarded entities under the mark, scoped to those it names: a queued call or an
/// outbox row it stores with the mark kept, a queued job it removes when run, a database resource the facade writes
/// after checking its name, a run's mark. Only Rust code enters it, for the length of its own write.
pub struct FrameworkWrites(());

impl FrameworkWrites {
    #[must_use]
    pub fn enter(entities: &'static [&'static str]) -> Self {
        FRAMEWORK_WRITES.with(|writes| writes.borrow_mut().push(entities));
        Self(())
    }
}

impl Drop for FrameworkWrites {
    fn drop(&mut self) {
        FRAMEWORK_WRITES.with(|writes| {
            writes.borrow_mut().pop();
        });
    }
}

fn framework_writing(simple: &str) -> bool {
    FRAMEWORK_WRITES.with(|writes| writes.borrow().iter().any(|entities| entities.contains(&simple)))
}

/// Whether a command over a mesh may not write, delete or move the resource at `location` by its name, on any storage:
/// `.env`, and a file of a kind the server runs, compiles or reads as configuration or keys: the script runners'
/// (`.xml`, `.js`), the template renderers' that run code (`.fancy`, `.html.fancy`, `.md.fancy`, `.fancy-locked`), and
/// `.mjs`, `.ts`, `.groovy`, `.ftl`, `.qvue`, `.tui.json`, `.toml`, `.properties`, `.sh`, `.wasm`, `.pem`, `.key`,
/// `.crt`, `.p12`. A file location (`file`, `runtime`, `component`, as `scheme:` or `scheme://`) is checked by its path
/// too ([`guarded_path`]).
///
/// Every segment is checked, not the last alone, so a parser that drops an empty segment (`dbresource://w/x.fancy/`) or
/// a trailing space finds nothing that passed; a `.` or `..` segment is refused, whatever it would resolve to; and every
/// `git://` location is refused: a commit a pipeline or a hook runs is code planted for later, and a repository's files
/// are changed from the web. So is every `disk://` one: it is the server's disk, where only the runtime's `tmp` is
/// written.
#[must_use]
pub fn guarded_location(location: &str) -> bool {
    let lower = location.trim().to_ascii_lowercase();
    let (scheme, rest) = lower.split_once(':').unwrap_or(("file", lower.as_str()));
    if matches!(scheme, "git" | "disk") {
        return true;
    }
    let segments: Vec<&str> = rest
        .split(['/', '\\'])
        .map(str::trim)
        .filter(|segment| !segment.is_empty())
        .collect();
    if segments.iter().any(|segment| matches!(*segment, "." | "..")) {
        return true;
    }
    segments.iter().any(|segment| guarded_name(segment))
}

/// A file name [`guarded_location`] refuses.
fn guarded_name(name: &str) -> bool {
    let name = name.trim_end_matches(['.', ' ']);
    if name == ".env" || name.starts_with(".env.") {
        return true;
    }
    const RUN: [&str; 18] = [
        ".xml",
        ".js",
        ".mjs",
        ".ts",
        ".groovy",
        ".ftl",
        ".qvue",
        ".tui.json",
        ".toml",
        ".properties",
        ".sh",
        ".wasm",
        ".fancy",
        ".fancy-locked",
        ".pem",
        ".key",
        ".crt",
        ".p12",
    ];
    RUN.iter().any(|ext| name.ends_with(ext))
}

/// Whether a command over a mesh may not write the file at `path` (a `file`, `runtime` or `component` location,
/// resolved): anything on the server's disk but under the runtime's `tmp` directory, its `..` resolved first, so
/// `runtime://tmp/../db` is the runtime's `db`.
#[must_use]
pub fn guarded_path(path: &std::path::Path, runtime_dir: &std::path::Path) -> bool {
    let normal = normalize(path);
    let tmp = normalize(&runtime_dir.join("tmp"));
    normal == tmp || !normal.starts_with(&tmp)
}

/// `path` with its `.` and `..` resolved by name, and its existing part by the file system (a symlink followed).
fn normalize(path: &std::path::Path) -> std::path::PathBuf {
    use std::path::Component;
    let mut out = std::path::PathBuf::new();
    for part in path.components() {
        match part {
            Component::ParentDir => {
                out.pop();
            }
            Component::CurDir => {}
            other => out.push(other.as_os_str()),
        }
    }
    // the longest part that exists, as the file system resolves it, and the rest after it
    let mut existing = out.clone();
    let mut rest = Vec::new();
    while !existing.exists() {
        match existing.file_name().map(std::ffi::OsStr::to_os_string) {
            Some(name) => {
                rest.push(name);
                existing.pop();
            }
            None => return out,
        }
    }
    let mut resolved = std::fs::canonicalize(&existing).unwrap_or(existing);
    for name in rest.into_iter().rev() {
        resolved.push(name);
    }
    resolved
}

/// Set the mark of a command over a mesh again in the current context, where work it handed on runs (an async closure,
/// a queued call, a request worker).
pub fn carry_mark(mesh: Option<&str>) {
    if let Some(mesh) = mesh.filter(|mesh| !mesh.is_empty()) {
        ExecutionContext::with_current(|ec| ec.set_mesh_origin(mesh));
    }
}

/// The mark an agent run carries (`MeshAdminRun`, kept for the run's life): one a line over a mesh started, or one
/// started under the mark (a child run, `ec.llm.startRun` from a command), for its steps, tool calls and resumes, whose
/// tools then run under the same refusals as the command line ([`guarded_write`]). A row that cannot be read marks the
/// run: it fails closed.
#[must_use]
pub fn run_mark(facade: &EntityFacade, run_id: &str) -> Option<String> {
    let found = facade.find(RUN_MARK).and_then(|find| {
        find.eq("agentRunId", Value::string(run_id))
            .disable_authz()
            .use_cache(false)
            .one()
    });
    match found {
        Ok(row) => row.and_then(|row| text_of(&row, "meshMark")),
        Err(error) => {
            tracing::error!("mesh admin: the mark of agent run {run_id} was not read, so it runs marked: {error}");
            Some(format!("agent run {run_id} (its mark unread)"))
        }
    }
}

/// Keep `mark` on agent run `run_id` for its whole life ([`run_mark`]): written only here, by the framework, before
/// the run is handed to the pool.
///
/// # Errors
///
/// When the row cannot be written.
pub fn mark_run(facade: &EntityFacade, run_id: &str, mark: &str) -> Result<(), LibError> {
    let _framework = FrameworkWrites::enter(RUN_MARK_ENTITIES);
    let mut row = facade.make_value(RUN_MARK)?;
    row.set("agentRunId", Value::string(run_id));
    row.set("meshMark", Value::string(mark));
    row.set("createdDate", stamp(now_millis()));
    row.create_or_update(facade)?;
    Ok(())
}

fn current_user() -> Option<String> {
    crate::user::current_user_id()
        .ok()
        .flatten()
        .filter(|id| !id.is_empty())
}

/// Why the current user may not turn admin on for an address, if not: its own address (`own`), `MESH_ADMIN`
/// (`mesh_admin`), a strong sign-in in the last hour (`strong`), and a request over IP (`over_ip`). The reason code;
/// the sign-in is asked first, so a browser form asks the user to confirm who they are.
pub fn may_enable(own: bool, mesh_admin: bool, over_ip: bool, strong: bool) -> Result<(), &'static str> {
    if !own {
        return Err("notFound");
    }
    if !mesh_admin {
        return Err("notAllowed");
    }
    if !strong {
        return Err("reauthRequired");
    }
    if !over_ip {
        return Err("notOverIp");
    }
    Ok(())
}

/// Why `granter` may not set the trusted mark on `user_id`, if not: another user's only, with `MESH_ADMIN_TRUST`.
pub fn may_grant(granter: &str, user_id: &str, holds_trust: bool) -> Result<(), &'static str> {
    if !holds_trust {
        return Err("notAllowed");
    }
    if granter == user_id {
        return Err("selfGrant");
    }
    Ok(())
}

fn refuse(code: &str, text: &str) -> Out {
    add_error(crate::l10n::localize(text).unwrap_or_else(|_| text.to_string()));
    Ok(out([("reasonCode", Value::string(code))]))
}

/// The current user's own address `address_id`, linked.
fn own_address(facade: &EntityFacade, user_id: &str, address_id: &str) -> Result<Option<Address>, LibError> {
    Ok(load_address(facade, address_id)?.filter(|address| address.active && address.user_id == user_id))
}

/// `get#MyMeshAdmin`: the instance's level, whether the user holds `MESH_ADMIN`, their addresses with their admin
/// switches (adminOn, adminThruDate, sessionOpen with its sessionExpireDate, hasCommandKey) and their trusted mark
/// (trust: grantedByName, reason, thruDate).
fn get_my_mesh_admin(_parameters: &Parameters, facade: &EntityFacade) -> Out {
    let Some(user_id) = current_user() else {
        return Ok(BTreeMap::new());
    };
    let Some(factory) = factory_now() else {
        return Ok(BTreeMap::new());
    };
    let now = now_millis();
    let rows = facade
        .find(ADDRESS)?
        .eq("userId", Value::string(&user_id))
        .condition(Condition::is_null("thruDate"))
        .order_by("linkedDate", false)
        .disable_authz()
        .list()?;
    let mut list = Vec::new();
    for row in rows.values() {
        let address = Address::of(row);
        let session = open_session(facade, &address.chat_address_id, now)?;
        let mut entry = moqui_lib::object::ValueMap::default();
        entry.insert("chatAddressId".to_string(), Value::string(&address.chat_address_id));
        entry.insert("addressName".to_string(), Value::string(&address.address_name));
        entry.insert("fingerprint".to_string(), Value::string(&address.fingerprint));
        entry.insert("adminOn".to_string(), Value::Bool(address.admin_on(now)));
        entry.insert(
            "adminThruDate".to_string(),
            address.admin_thru.map_or(Value::Null, Value::I64),
        );
        entry.insert("sessionOpen".to_string(), Value::Bool(session.is_some()));
        entry.insert(
            "sessionExpireDate".to_string(),
            session.map_or(Value::Null, |session| Value::I64(session.expire)),
        );
        entry.insert("hasCommandKey".to_string(), Value::Bool(address.key != Key::None));
        list.push(Value::Map(entry));
    }
    let trust = trust_of(facade, &user_id, now)?.map(|row| {
        let mut entry = moqui_lib::object::ValueMap::default();
        let granted_by = text_of(&row, "grantedByUserId").unwrap_or_default();
        entry.insert(
            "grantedByName".to_string(),
            Value::string(display_name(facade, &granted_by)),
        );
        entry.insert(
            "reason".to_string(),
            Value::string(text_of(&row, "reason").unwrap_or_default()),
        );
        entry.insert(
            "thruDate".to_string(),
            millis_of(&row, "thruDate").map_or(Value::Null, Value::I64),
        );
        Value::Map(entry)
    });
    let level = match level(&factory) {
        Level::Off => "off",
        Level::Registered => "registered",
        Level::Admin => "admin",
    };
    Ok(out([
        ("level", Value::string(level)),
        (
            "mayAdmin",
            Value::Bool(crate::user::has_permission(MESH_ADMIN).unwrap_or(false)),
        ),
        ("addressList", Value::List(list)),
        ("trust", trust.unwrap_or(Value::Null)),
        ("sessionMinutes", Value::I64(session_minutes(&factory))),
    ]))
}

fn display_name(facade: &EntityFacade, user_id: &str) -> String {
    facade
        .find(ACCOUNT)
        .and_then(|find| find.eq("userId", Value::string(user_id)).disable_authz().one())
        .ok()
        .flatten()
        .and_then(|row| text_of(&row, "userFullName").or_else(|| text_of(&row, "username")))
        .unwrap_or_else(|| user_id.to_string())
}

/// `enable#AddressAdmin`: turn admin commands on for the current user's address `chatAddressId`, until `thruDate`
/// (epoch millis or a date, optional): their own address, `MESH_ADMIN`, a request over IP, and a strong sign-in (a
/// password and a second factor, or SSO) in the last hour; else reasonCode notFound, notAllowed, notOverIp or
/// reauthRequired (with the response header that has a browser form ask the user to confirm who they are).
fn enable_address_admin(parameters: &Parameters, facade: &EntityFacade) -> Out {
    let Some(user_id) = current_user() else {
        return refuse("notAllowed", "Sign in to do this");
    };
    let address_id = param(parameters, "chatAddressId").unwrap_or_default();
    let address = own_address(facade, &user_id, &address_id)?;
    let decided = may_enable(
        address.is_some(),
        crate::user::has_permission(MESH_ADMIN).unwrap_or(false),
        over_ip(),
        crate::user::strong_recent_auth(ENABLE_STRONG_AUTH_MILLIS),
    );
    let Some(address) = address else {
        return refuse("notFound", "No such radio of yours");
    };
    match decided {
        Ok(()) => {}
        Err("reauthRequired") => {
            crate::web::set_header(super::recent_auth::REAUTH_HEADER, Some("required"));
            return refuse(
                "reauthRequired",
                "Confirm it is you with your password and second factor: sign in again to do this",
            );
        }
        Err(code) => return refuse(code, "Admin commands over the mesh are not available to you"),
    }
    let now = now_millis();
    let thru = date_millis(parameters.get("thruDate"));
    if thru.is_some_and(|thru| thru <= now) {
        return refuse("badDate", "The end date must be in the future");
    }
    update_address(
        facade,
        &address.chat_address_id,
        vec![
            ("adminEnabled", Value::string("Y")),
            ("adminFromDate", stamp(now)),
            ("adminThruDate", thru.map_or(Value::Null, stamp)),
            ("failureCount", Value::I64(0)),
            ("nextAttemptDate", Value::Null),
        ],
    )?;
    audit(facade, &address, "mesh-session", "admin turned on over IP", 0);
    Ok(BTreeMap::new())
}

/// Epoch millis of a date parameter (a `Timestamp` parameter, or millis); None when empty.
fn date_millis(value: Option<&Value>) -> Option<i64> {
    let value = value.filter(|value| !moqui_lib::object::is_empty(value))?;
    crate::user::value_millis(value).or_else(|| to_plain_string(value).trim().parse::<i64>().ok())
}

/// `disable#AddressAdmin`: admin off for the current user's address `chatAddressId` (or anyone's, for a holder of
/// `MESH_ADMIN_TRUST`), its sessions ended.
fn disable_address_admin(parameters: &Parameters, facade: &EntityFacade) -> Out {
    let Some(user_id) = current_user() else {
        return refuse("notAllowed", "Sign in to do this");
    };
    if !over_ip() {
        return refuse(
            "notOverIp",
            "Admin commands over the mesh are changed only from a signed-in session",
        );
    }
    let address_id = param(parameters, "chatAddressId").unwrap_or_default();
    let admin = crate::user::has_permission(MESH_ADMIN_TRUST).unwrap_or(false);
    let Some(address) = load_address(facade, &address_id)?.filter(|address| admin || address.user_id == user_id) else {
        return refuse("notFound", "No such radio of yours");
    };
    end_sessions(facade, &address, "admin off", now_millis());
    update_address(
        facade,
        &address.chat_address_id,
        vec![("adminEnabled", Value::string("N"))],
    )?;
    audit(facade, &address, "mesh-session", "admin turned off over IP", 0);
    Ok(BTreeMap::new())
}

/// `lock#AllAddresses`: `lock all` over IP: the current user's (no `userId`), or `userId`'s for a holder of
/// `MESH_ADMIN_TRUST`. Out: addressCount, the addresses turned off.
fn lock_all_addresses(parameters: &Parameters, facade: &EntityFacade) -> Out {
    let Some(me) = current_user() else {
        return refuse("notAllowed", "Sign in to do this");
    };
    let user_id = param(parameters, "userId").unwrap_or_else(|| me.clone());
    if user_id != me && !crate::user::has_permission(MESH_ADMIN_TRUST).unwrap_or(false) {
        return refuse("notAllowed", "Admin commands over the mesh are not available to you");
    }
    let by = username_of(facade, &me);
    let count = lock_all(facade, &user_id, &by, now_millis())?;
    Ok(out([("addressCount", Value::I64(i64::try_from(count).unwrap_or(0)))]))
}

/// `create#CommandKey`: a new command key for the current user's address `chatAddressId` (an app's, at linking, over
/// IP), answered this once as `commandKey` (32 bytes, unpadded base64url) and kept encrypted; the counter starts again.
fn create_command_key(parameters: &Parameters, facade: &EntityFacade) -> Out {
    let Some(user_id) = current_user() else {
        return refuse("notAllowed", "Sign in to do this");
    };
    if !over_ip() {
        return refuse("notOverIp", "A command key is made only from a signed-in app");
    }
    let address_id = param(parameters, "chatAddressId").unwrap_or_default();
    let Some(address) = own_address(facade, &user_id, &address_id)? else {
        return refuse("notFound", "No such radio of yours");
    };
    // an app links this radio, key or no key: it is told the server's addresses when they change, from those it has now
    // over IP (CM15, moqui-channels mesh::whereabouts); kept even when the key is refused below
    let linked = vec![
        ("appLinkedDate", stamp(now_millis())),
        (
            "whereSentText",
            factory_now().map_or(Value::Null, |factory| Value::string(where_text(&factory))),
        ),
        ("whereSentDate", Value::Null),
    ];
    super::chat_bridge::force_new(facade, ADDRESS, || {
        update_address(facade, &address.chat_address_id, linked)
    })?;
    // the key replaces the one the app holds: as turning admin on, it needs a strong sign-in in the last hour
    if !crate::user::strong_recent_auth(ENABLE_STRONG_AUTH_MILLIS) {
        crate::web::set_header(super::recent_auth::REAUTH_HEADER, Some("required"));
        return refuse(
            "reauthRequired",
            "Confirm it is you with your password and second factor: sign in again to do this",
        );
    }
    let key = new_command_key()?;
    update_address(
        facade,
        &address.chat_address_id,
        vec![
            ("commandKey", Value::string(&key)),
            (
                "commandLoginKey",
                crate::user::session::device_key().map_or(Value::Null, Value::string),
            ),
            ("lastCounter", Value::I64(0)),
        ],
    )?;
    audit(facade, &address, "mesh-session", "command key made over IP", 0);
    Ok(out([("commandKey", Value::string(key))]))
}

/// End the command keys the device key `hashed` (its stored hash) made, as it is revoked or signs out: the key goes, the
/// address's open sessions end, and admin is off for it until its user turns it on again, since a line of it would need
/// no MAC now. The radio stays linked. In a transaction of its own; a failure is logged and the rest go on.
pub(crate) fn forget_device_key(facade: &EntityFacade, hashed: &str) {
    if hashed.is_empty() || !crate::entity::info::is_entity_defined(facade, ADDRESS) {
        return;
    }
    let _authz = ExecutionContext::with_current(ExecutionContext::disable_authz);
    let rows = facade
        .find(ADDRESS)
        .and_then(|find| find.eq("commandLoginKey", Value::string(hashed)).disable_authz().list());
    let rows = match rows {
        Ok(rows) => rows,
        Err(error) => {
            tracing::error!("mesh admin: the command keys of a revoked device key were not read: {error}");
            return;
        }
    };
    for row in rows.values() {
        let address = Address::of(row);
        end_sessions(facade, &address, "device revoked", now_millis());
        let ended = super::chat_bridge::force_new(facade, ADDRESS, || {
            update_address(
                facade,
                &address.chat_address_id,
                vec![
                    ("commandKey", Value::Null),
                    ("commandLoginKey", Value::Null),
                    ("adminEnabled", Value::string("N")),
                ],
            )
        });
        match ended {
            Ok(()) => audit(
                facade,
                &address,
                "mesh-session",
                "command key ended with its device, admin off",
                0,
            ),
            Err(error) => tracing::error!(
                "mesh admin: the command key of address {} was not ended with its device: {error}",
                address.chat_address_id
            ),
        }
    }
}

/// Move the command keys the device key `old_key` made to its renewal `new_key` (both stored hashes), so they end with
/// it. In the renewal's transaction.
///
/// # Errors
///
/// Returns an error when a row cannot be read or written; the renewal then fails.
pub(crate) fn move_device_key(facade: &EntityFacade, old_key: &str, new_key: &str) -> Result<(), LibError> {
    if !crate::entity::info::is_entity_defined(facade, ADDRESS) {
        return Ok(());
    }
    facade
        .find(ADDRESS)?
        .eq("commandLoginKey", Value::string(old_key))
        .disable_authz()
        .update_all([("commandLoginKey".to_string(), Value::string(new_key))])?;
    Ok(())
}

/// `end#DeviceCommandKey` (internal): [`forget_device_key`] for an administrator's end of a device key (Identity.js).
fn end_device_command_key(parameters: &Parameters, facade: &EntityFacade) -> Out {
    forget_device_key(facade, &param(parameters, "userLoginKeyId").unwrap_or_default());
    Ok(BTreeMap::new())
}

/// `find#MeshAdmins` (`MESH_ADMIN_TRUST`): the trusted marks in force (trustList: meshAdminTrustId, userId, userName,
/// grantedByName, reason, fromDate, thruDate) and the addresses with admin on (addressList: chatAddressId, userId,
/// userName, addressName, fingerprint, adminThruDate, sessionOpen).
fn find_mesh_admins(_parameters: &Parameters, facade: &EntityFacade) -> Out {
    if !crate::user::has_permission(MESH_ADMIN_TRUST).unwrap_or(false) {
        return refuse("notAllowed", "Admin commands over the mesh are not available to you");
    }
    let now = now_millis();
    let trusts = facade.find(TRUST)?.order_by("fromDate", true).disable_authz().list()?;
    let mut trust_list = Vec::new();
    for row in trusts.values() {
        if millis_of(row, "thruDate").is_some_and(|thru| thru <= now) {
            continue;
        }
        let user_id = text_of(row, "userId").unwrap_or_default();
        let mut entry = moqui_lib::object::ValueMap::default();
        entry.insert(
            "meshAdminTrustId".to_string(),
            Value::string(text_of(row, "meshAdminTrustId").unwrap_or_default()),
        );
        entry.insert("userId".to_string(), Value::string(&user_id));
        entry.insert("userName".to_string(), Value::string(display_name(facade, &user_id)));
        entry.insert(
            "grantedByName".to_string(),
            Value::string(display_name(
                facade,
                &text_of(row, "grantedByUserId").unwrap_or_default(),
            )),
        );
        entry.insert(
            "reason".to_string(),
            Value::string(text_of(row, "reason").unwrap_or_default()),
        );
        entry.insert(
            "fromDate".to_string(),
            millis_of(row, "fromDate").map_or(Value::Null, Value::I64),
        );
        entry.insert(
            "thruDate".to_string(),
            millis_of(row, "thruDate").map_or(Value::Null, Value::I64),
        );
        trust_list.push(Value::Map(entry));
    }
    let addresses = facade
        .find(ADDRESS)?
        .eq("adminEnabled", Value::string("Y"))
        .condition(Condition::is_null("thruDate"))
        .disable_authz()
        .list()?;
    let mut address_list = Vec::new();
    for row in addresses.values() {
        let address = Address::of(row);
        if !address.admin_on(now) {
            continue;
        }
        let session = open_session(facade, &address.chat_address_id, now)?;
        let mut entry = moqui_lib::object::ValueMap::default();
        entry.insert("chatAddressId".to_string(), Value::string(&address.chat_address_id));
        entry.insert("userId".to_string(), Value::string(&address.user_id));
        entry.insert(
            "userName".to_string(),
            Value::string(display_name(facade, &address.user_id)),
        );
        entry.insert("addressName".to_string(), Value::string(&address.address_name));
        entry.insert("fingerprint".to_string(), Value::string(&address.fingerprint));
        entry.insert(
            "adminThruDate".to_string(),
            address.admin_thru.map_or(Value::Null, Value::I64),
        );
        entry.insert("sessionOpen".to_string(), Value::Bool(session.is_some()));
        address_list.push(Value::Map(entry));
    }
    Ok(out([
        ("trustList", Value::List(trust_list)),
        ("addressList", Value::List(address_list)),
    ]))
}

/// `grant#AdminTrust`: the trusted mark on `userId` (who then unlocks with `unlock` alone), with `reason` and an
/// optional `thruDate`: by a holder of `MESH_ADMIN_TRUST`, never on themselves (reasonCode selfGrant), after a recent
/// sign-in (as an administrator's other actions on another account). A mark in force is replaced.
fn grant_admin_trust(parameters: &Parameters, facade: &EntityFacade) -> Out {
    let Some(me) = current_user() else {
        return refuse("notAllowed", "Sign in to do this");
    };
    let user_id = param(parameters, "userId").unwrap_or_default();
    match may_grant(
        &me,
        &user_id,
        crate::user::has_permission(MESH_ADMIN_TRUST).unwrap_or(false),
    ) {
        Ok(()) => {}
        Err("selfGrant") => return refuse("selfGrant", "Another administrator marks you trusted, never you"),
        Err(code) => return refuse(code, "Admin commands over the mesh are not available to you"),
    }
    if !over_ip() {
        return refuse("notOverIp", "The trusted mark is set only from a signed-in session");
    }
    let reason = param(parameters, "reason").unwrap_or_default();
    if reason.is_empty() {
        return refuse("noReason", "Say why this user is trusted");
    }
    let exists = facade
        .find(ACCOUNT)?
        .eq("userId", Value::string(&user_id))
        .disable_authz()
        .one()?
        .is_some();
    if !exists {
        return refuse("notFound", "No such user");
    }
    if !super::recent_auth::require_recent_auth() {
        return Ok(out([("reasonCode", Value::string("reauthRequired"))]));
    }
    let now = now_millis();
    let thru = date_millis(parameters.get("thruDate"));
    if thru.is_some_and(|thru| thru <= now) {
        return refuse("badDate", "The end date must be in the future");
    }
    end_trust_of(facade, &user_id, &me, now)?;
    let id = crate::user::random_string(22)?;
    let mut row = facade.make_value(TRUST)?;
    row.set("meshAdminTrustId", Value::string(&id));
    row.set("userId", Value::string(&user_id));
    row.set("grantedByUserId", Value::string(&me));
    row.set("reason", Value::string(&reason));
    row.set("fromDate", stamp(now));
    if let Some(thru) = thru {
        row.set("thruDate", stamp(thru));
    }
    row.create(facade)?;
    let by = username_of(facade, &me);
    audit_user(
        facade,
        &user_id,
        "mesh-session",
        &format!("trusted mark set by {by}"),
        &format!("user {user_id}"),
    );
    notify(
        UNLOCK_TOPIC,
        Some(&user_id),
        &format!(
            "{by} marked {} trusted to unlock admin commands from a radio without a second factor",
            display_name(facade, &user_id)
        ),
    );
    Ok(out([("meshAdminTrustId", Value::string(id))]))
}

/// End every trusted mark of `user_id` in force now (`by` ended it).
fn end_trust_of(facade: &EntityFacade, user_id: &str, by: &str, now: i64) -> Result<(), LibError> {
    let rows = facade
        .find(TRUST)?
        .eq("userId", Value::string(user_id))
        .disable_authz()
        .list()?;
    for row in rows.values() {
        if millis_of(row, "thruDate").is_some_and(|thru| thru <= now) {
            continue;
        }
        facade
            .find(TRUST)?
            .eq(
                "meshAdminTrustId",
                Value::string(text_of(row, "meshAdminTrustId").unwrap_or_default()),
            )
            .disable_authz()
            .update_all(vec![
                ("thruDate".to_string(), stamp(now)),
                ("endedByUserId".to_string(), Value::string(by)),
            ])?;
    }
    Ok(())
}

/// `end#AdminTrust` (`MESH_ADMIN_TRUST`): the trusted mark of `userId` ends now.
fn end_admin_trust(parameters: &Parameters, facade: &EntityFacade) -> Out {
    let Some(me) = current_user() else {
        return refuse("notAllowed", "Sign in to do this");
    };
    if !crate::user::has_permission(MESH_ADMIN_TRUST).unwrap_or(false) {
        return refuse("notAllowed", "Admin commands over the mesh are not available to you");
    }
    if !over_ip() {
        return refuse("notOverIp", "The trusted mark is changed only from a signed-in session");
    }
    let user_id = param(parameters, "userId").unwrap_or_default();
    end_trust_of(facade, &user_id, &me, now_millis())?;
    let by = username_of(facade, &me);
    audit_user(
        facade,
        &user_id,
        "mesh-session",
        &format!("trusted mark ended by {by}"),
        &format!("user {user_id}"),
    );
    notify(
        UNLOCK_TOPIC,
        Some(&user_id),
        &format!(
            "{by} ended the trusted mark of {}: their radios unlock with a code again",
            display_name(facade, &user_id)
        ),
    );
    Ok(BTreeMap::new())
}

#[cfg(test)]
#[path = "mesh_admin_tests.rs"]
mod tests;
