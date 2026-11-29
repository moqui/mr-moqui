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

//! A listener change for every member of the cluster, and the summary of this member's listeners its `ClusterMember`
//! row carries (plans/archive/Runtime-Config.md §3.6, RC10).
//!
//! **`allMembers`.** A change that asks for it ([`super::Change::all_members`]) is checked here as any change is (its
//! values, the port check, the guards), then published on the cluster topic [`crate::notify::LISTENER_CHANGE`] before
//! it is kept and applied here, through the cluster's own fan-out ([`crate::cluster::publish`]) and so over whichever
//! transport the cluster uses. A change refused here is published nowhere. The message ([`MemberChange`]) carries the
//! settings the change writes, as selectors and values (never a secret, and an address only when it is none, every
//! address or loopback: [`refused_for_all`]), the reason, who asked and the member they asked on, the public HTTP and
//! dependents confirmations given there, `persist` and `endNow`, an id and the time it was made, and is signed with an
//! HMAC under a key derived from the cluster's shared `cluster-member@tls-key` ([`signing_key`]), over all of that.
//! `confirmLockout` does not travel: it answered this member's own guard, so each other member refuses a change that
//! would leave it no way in, and locking out every member takes a change on each. It is refused for the cluster
//! listener, and for SSH turned off or moved while the cluster's transport is SSH, which on every member at once would
//! cut the members off from each other and from the topic the change travels on; from the operator socket, this
//! server's own way back, whose access says nothing of the other members; and on a member with no cluster key to sign
//! with, rather than send it unsigned.
//!
//! **Receiving.** A member that receives one ([`receive`], from [`crate::cluster::apply_remote`], on the receiving
//! transport's request worker) checks its shape, size and characters, then its signature (in constant time), then that it
//! was made within the last [`MAX_AGE_MS`] (and not more than [`MAX_AHEAD_MS`] ahead, for clocks that differ), and
//! skips one it made or applied already; what it refuses there is logged at a rate a flood cannot raise. The rest goes
//! on a bounded queue of its own ([`INBOX_MAX`], one worker per factory, in the order they came; a full queue drops and
//! logs), so the sender is answered at once. The worker takes a change only from a live member of this member's own
//! cluster by its row (its material, so not another cluster's on the same database), once by its id; refuses, whoever
//! sent it, what `allMembers` refuses where a change is made and settings other than those the change it names writes
//! here; and makes the same change of itself through [`super::change`] as [`Actor::Member`]. So it checks the values
//! again, keeps the settings in its own `runtime/.env` (or as a process property until the restart where its OS
//! environment names one, as a change made there would), asks its own registry for a pass, and logs and audits it
//! naming the user, the member it came from and that it came from the cluster. Its own guards apply: a change that
//! leaves it no way in over the network is refused always, and plain HTTP in public or a listener off under what
//! depends on it unless that confirmation came with it, each refusal logged and audited; it never applies silently
//! what its guards refuse. A port it cannot bind is no refusal: the pass records the listener Failed with the holder,
//! and the registry's retry tries again. What a member does is its own: one that fails tells no one, and the others go
//! on; its row's summary shows it.
//!
//! **The summary** ([`summary`], [`summary_of`]): what this member's switched listeners are doing, from the registry's
//! published snapshot ([`super::ListenerControl::listeners`]), never a probe of a port, written with each heartbeat
//! ([`crate::cluster::heartbeat`]) and shown on System Home's members table.

use std::collections::{BTreeMap, HashSet, VecDeque};
use std::net::{IpAddr, SocketAddr};
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::{Arc, Mutex};

use base64::Engine as _;
use hmac::{KeyInit as _, Mac as _};
use moqui_lib::sync::lock;
use serde_json::{json, Value as Json};
use sha2::{Digest as _, Sha256};

use super::carried::SUB_SERVICES;
use super::manage::{host_selector, on_loopback, written, Actor, Change, Refusal, RefusalKind, OWN_SETTINGS};
use super::{control, ListenerInfo, SSH_SWITCH, SWITCHES};
use crate::context::conf_env;
use crate::context::{framework_thread, ExecutionContextFactory};
use crate::startup::State;

/// The cluster listener's row name: not switched by a change, and never for all members.
pub const CLUSTER_LISTENER: &str = "Cluster";
/// The longest summary a member's row keeps (`ClusterMember.listenerSummary`, a `text-medium`).
pub const SUMMARY_MAX: usize = 255;
/// The summary of a member whose switched listeners are all off.
pub const NONE_ON: &str = "none on";
/// How many change ids a member keeps to apply each change once: far more than are made between redeliveries.
const SEEN_KEPT: usize = 256;
/// The longest change id, member id, user name and listener or service name a message may carry.
const ID_MAX: usize = 255;
/// The most settings a message may carry: a switch, a port, a host and an own setting.
const SETTINGS_MAX: usize = 8;
/// The longest selector and value of a setting a message may carry.
const SETTING_MAX: usize = 500;
/// The longest reason a message may carry, as a change takes it.
const REASON_MAX: usize = 500;
/// How old a change may be when a member receives it: the cluster's sender posts within a second or so, its retries
/// within a few, and a peer that was down misses it anyway (and is told to clear its caches); older is a replay.
pub const MAX_AGE_MS: i64 = 120_000;
/// How far ahead of this member's clock a change may be stamped: the members' clocks may differ a little.
pub const MAX_AHEAD_MS: i64 = 60_000;
/// How many received changes wait for a member's worker; past this one is dropped and logged.
pub const INBOX_MAX: usize = 64;
/// The label of the signing key's derivation from the cluster key, its own so the key is good for nothing else (the
/// SSH channel derives its keys under labels of their own).
const SIGNING_LABEL: &[u8] = b"moqui cluster listener change hmac\0";
/// What a signature covers before the change's fields, so it is good for no other message.
const SIGNED_CONTEXT: &[u8] = b"moqui-listener-change-v1\0";

type ChangeMac = hmac::Hmac<Sha256>;

/// What an `allMembers` change told the cluster: the answer says it was published and to how many members, not
/// whether they applied it (each member's row shows that, [`summary`]).
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Published {
    /// The change's id, which each member applies once; empty when none could be made.
    pub change_id: String,
    /// The other members of this server's cluster (live by their rows, of its material) when it was published: those
    /// it went to. None when the member table could not be read.
    pub members: Option<usize>,
    /// Why it went to no member: this server is in no cluster, or it could not be published.
    pub problem: Option<String>,
    /// `confirmLockout` was given: it applies to this member alone.
    pub lockout_here_only: bool,
}

impl Published {
    /// A note for the answer: to how many members it was published, and where to see what each did; or why it went to
    /// none.
    #[must_use]
    pub fn note(&self) -> String {
        let mut note = if let Some(problem) = &self.problem {
            format!("Not published to the cluster: {problem}. It applies here only")
        } else {
            let members = match self.members {
                Some(0) => {
                    "no other member the cluster knows of now (one that joins later does not get it)".to_string()
                }
                Some(1) => "the 1 other member the cluster knows of".to_string(),
                Some(count) => format!("the {count} other members the cluster knows of"),
                None => "the cluster's other members (the member table could not be read to count them)".to_string(),
            };
            format!(
                "Published to the cluster (change {}) for {members}: each applies it to itself with its own guards and \
                 logs its own outcome; System Home's members table shows each one's listeners from its next heartbeat",
                self.change_id
            )
        };
        if self.lockout_here_only {
            note.push_str(
                ". confirmLockout applies to this server alone: each other member refuses a change that would leave it no \
                 way in over the network, so locking out every member takes a change on each",
            );
        }
        note
    }
}

/// A listener change as the cluster carries it to the other members (`allMembers`), on [`crate::notify::LISTENER_CHANGE`].
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct MemberChange {
    /// Its id, which each member applies once.
    pub change_id: String,
    /// The member it was made on, by its instance id.
    pub from: String,
    /// When it was made there, in epoch milliseconds by that member's clock: a member refuses one older than
    /// [`MAX_AGE_MS`].
    pub issued_at: i64,
    /// Who asked there, as that member names them.
    pub user: String,
    /// The listener's row name, and the service carried on it the change switches in its place.
    pub listener: String,
    pub service: Option<String>,
    /// The settings the change writes, as the member it was made on validated them (the switch first), whatever that
    /// member already had: each member writes those that change for it.
    pub settings: Vec<(String, String)>,
    pub reason: String,
    pub persist: bool,
    pub end_now: bool,
    /// The confirmations given where it was made that a receiving member's guards take as their own: not
    /// `confirmLockout`, which no member takes from another.
    pub confirm_public_http: bool,
    pub confirm_dependents: bool,
    /// The HMAC-SHA256 of [`Self::signed_bytes`] under [`signing_key`], in lower-case hex; empty before it is signed.
    pub signature: String,
}

/// `text` as it goes into what a signature covers: its length, then its bytes, so no two field lists run together.
fn push_field(out: &mut Vec<u8>, text: &str) {
    out.extend_from_slice(&(text.len() as u64).to_be_bytes());
    out.extend_from_slice(text.as_bytes());
}

impl MemberChange {
    /// The message's body: `changeId`, `from`, `issuedAt`, `user`, `listener`, `service`, `settings` (each `selector` and
    /// `value`), `reason`, `persist`, `endNow`, `confirmPublicHttp`, `confirmDependents` and `signature`.
    #[must_use]
    pub fn to_json(&self) -> Json {
        let settings: Vec<Json> = self
            .settings
            .iter()
            .map(|(selector, value)| json!({"selector": selector, "value": value}))
            .collect();
        json!({
            "changeId": self.change_id,
            "from": self.from,
            "issuedAt": self.issued_at,
            "user": self.user,
            "listener": self.listener,
            "service": self.service,
            "settings": settings,
            "reason": self.reason,
            "persist": self.persist,
            "endNow": self.end_now,
            "confirmPublicHttp": self.confirm_public_http,
            "confirmDependents": self.confirm_dependents,
            "signature": self.signature,
        })
    }

    /// A message's body read back, checked for shape, size and characters: an id of letters, digits, `-` and `_`; a
    /// member, a user and a listener named, with no control character in them (they go on the audit log); a time; one
    /// to [`SETTINGS_MAX`] settings; a reason of at most [`REASON_MAX`] characters. A flag left out is false, `persist`
    /// true. The signature is read, not checked ([`Self::signed_by`]).
    ///
    /// # Errors
    ///
    /// What is missing, out of bounds or holds a control character.
    pub fn from_json(body: &Json) -> Result<Self, String> {
        let text = |name: &str, max: usize, required: bool| -> Result<Option<String>, String> {
            match body.get(name) {
                None | Some(Json::Null) if required => Err(format!("{name} is missing")),
                None | Some(Json::Null) => Ok(None),
                Some(Json::String(text)) if text.chars().count() > max => {
                    Err(format!("{name} is longer than {max} characters"))
                }
                Some(Json::String(text)) if text.chars().any(char::is_control) => {
                    Err(format!("{name} holds a control character"))
                }
                Some(Json::String(text)) if required && text.trim().is_empty() => Err(format!("{name} is empty")),
                Some(Json::String(text)) => Ok(Some(text.clone())),
                Some(_) => Err(format!("{name} is not text")),
            }
        };
        let required = |name: &str, max: usize| text(name, max, true).map(Option::unwrap_or_default);
        let flag = |name: &str, default: bool| match body.get(name) {
            None | Some(Json::Null) => Ok(default),
            Some(Json::Bool(flag)) => Ok(*flag),
            _ => Err(format!("{name} is not true or false")),
        };
        let change_id = required("changeId", ID_MAX)?;
        if !change_id
            .chars()
            .all(|c| c.is_ascii_alphanumeric() || c == '-' || c == '_')
        {
            return Err("changeId holds more than letters, digits, - and _".to_string());
        }
        let Some(issued_at) = body.get("issuedAt").and_then(Json::as_i64) else {
            return Err("issuedAt is not a time in epoch milliseconds".to_string());
        };
        let Some(Json::Array(listed)) = body.get("settings") else {
            return Err("settings is not a list".to_string());
        };
        if listed.is_empty() || listed.len() > SETTINGS_MAX {
            return Err(format!("settings has {} entries: 1 to {SETTINGS_MAX}", listed.len()));
        }
        let mut settings = Vec::with_capacity(listed.len());
        for entry in listed {
            let part = |name: &str| match entry.get(name) {
                Some(Json::String(text))
                    if text.chars().count() <= SETTING_MAX && !text.chars().any(char::is_control) =>
                {
                    Ok(text.clone())
                }
                _ => Err(format!(
                    "a setting's {name} is not text of at most {SETTING_MAX} characters with no control character"
                )),
            };
            settings.push((part("selector")?, part("value")?));
        }
        Ok(Self {
            change_id,
            from: required("from", ID_MAX)?,
            issued_at,
            user: required("user", ID_MAX)?,
            listener: required("listener", ID_MAX)?,
            service: text("service", ID_MAX, false)?.filter(|service| !service.trim().is_empty()),
            settings,
            reason: text("reason", REASON_MAX, false)?.unwrap_or_default(),
            persist: flag("persist", true)?,
            end_now: flag("endNow", false)?,
            confirm_public_http: flag("confirmPublicHttp", false)?,
            confirm_dependents: flag("confirmDependents", false)?,
            signature: text("signature", 128, false)?.unwrap_or_default(),
        })
    }

    /// What the signature covers: a context of its own, then every field but the signature, each its length and bytes,
    /// so it binds the change id, the member it came from and the time it was made to everything it changes.
    #[must_use]
    pub fn signed_bytes(&self) -> Vec<u8> {
        let mut out = SIGNED_CONTEXT.to_vec();
        push_field(&mut out, &self.change_id);
        push_field(&mut out, &self.from);
        push_field(&mut out, &self.issued_at.to_string());
        push_field(&mut out, &self.user);
        push_field(&mut out, &self.listener);
        push_field(&mut out, if self.service.is_some() { "1" } else { "0" });
        push_field(&mut out, self.service.as_deref().unwrap_or_default());
        push_field(&mut out, &self.settings.len().to_string());
        for (selector, value) in &self.settings {
            push_field(&mut out, selector);
            push_field(&mut out, value);
        }
        push_field(&mut out, &self.reason);
        let flags: String = [
            self.persist,
            self.end_now,
            self.confirm_public_http,
            self.confirm_dependents,
        ]
        .iter()
        .map(|flag| if *flag { '1' } else { '0' })
        .collect();
        push_field(&mut out, &flags);
        out
    }

    /// Sign it with `key` ([`signing_key`]).
    pub fn sign(&mut self, key: &[u8]) {
        let Ok(mut mac) = ChangeMac::new_from_slice(key) else {
            return;
        };
        mac.update(&self.signed_bytes());
        self.signature = moqui_lib::codec::hex_encode(&mac.finalize().into_bytes());
    }

    /// Whether its signature is `key`'s over what it says, compared in constant time; false for one unsigned.
    #[must_use]
    pub fn signed_by(&self, key: &[u8]) -> bool {
        let Some(tag) = hex_decode(&self.signature) else {
            return false;
        };
        let Ok(mut mac) = ChangeMac::new_from_slice(key) else {
            return false;
        };
        mac.update(&self.signed_bytes());
        mac.verify_slice(&tag).is_ok()
    }

    /// The state it asks for, from the switch it writes (a service's when it names one), for the audit line of a
    /// refusal before it is taken back to a change; none when it writes no switch.
    #[must_use]
    pub fn asked_on(&self) -> Option<bool> {
        let entry = SWITCHES
            .iter()
            .find(|entry| entry.name.eq_ignore_ascii_case(self.listener.trim()));
        self.settings.iter().find_map(|(selector, value)| match &self.service {
            Some(name) => SUB_SERVICES
                .iter()
                .find(|service| service.name == name.trim())
                .filter(|service| conf_env::same_selector(service.selector, selector))
                .map(|_| value != "false"),
            None => entry
                .filter(|entry| conf_env::same_selector(entry.enabled, selector))
                .map(|_| value == "true"),
        })
    }

    /// The change this member makes of itself: each setting the message names taken back to the field of a change
    /// that writes it (the listener's switch, port, address or own setting, or the service's switch), so the change is
    /// checked here by the same rules as where it was made. No `confirmLockout`, whatever the sender confirmed, and not
    /// for all members again: a received change is not published.
    ///
    /// # Errors
    ///
    /// A listener or service this server does not know, a selector no change of it writes (or one named twice), a
    /// switch written other than `true` or `false`, or a listener change without its switch.
    pub fn to_change(&self) -> Result<Change, String> {
        let Some(entry) = SWITCHES
            .iter()
            .find(|entry| entry.name.eq_ignore_ascii_case(self.listener.trim()))
        else {
            return Err(format!("no listener here is named \"{}\"", self.listener));
        };
        let mut change = Change {
            name: entry.name.to_string(),
            reason: self.reason.clone(),
            persist: self.persist,
            end_now: self.end_now,
            confirm_public_http: self.confirm_public_http,
            confirm_dependents: self.confirm_dependents,
            ..Change::default()
        };
        let switch_value = |value: &str| match value {
            "true" => Ok(true),
            "false" => Ok(false),
            _ => Err(format!("a switch is written true or false, not \"{value}\"")),
        };
        let mut seen: Vec<&str> = Vec::new();
        let mut switched = false;
        for (selector, value) in &self.settings {
            if seen.iter().any(|known| conf_env::same_selector(known, selector)) {
                return Err(format!("{selector} is named twice"));
            }
            seen.push(selector);
            if let Some(name) = &self.service {
                let service = SUB_SERVICES
                    .iter()
                    .find(|service| service.name == name.trim() && service.carried_on(entry.name))
                    .ok_or_else(|| format!("{} carries no service \"{name}\" here", entry.name))?;
                if !conf_env::same_selector(service.selector, selector) {
                    return Err(format!(
                        "{selector} is not the switch of {}'s {}",
                        entry.name, service.name
                    ));
                }
                change.service = Some(service.name.to_string());
                change.enabled = value != "false";
                change.service_value = change.enabled.then(|| value.clone());
                switched = true;
            } else if conf_env::same_selector(entry.enabled, selector) {
                change.enabled = switch_value(value)?;
                switched = true;
            } else if entry.port().is_some_and(|port| conf_env::same_selector(port, selector)) {
                change.port = Some(value.clone());
            } else if host_selector(entry.name).is_some_and(|host| conf_env::same_selector(host, selector)) {
                change.host = Some(value.clone());
            } else if let Some(own) = OWN_SETTINGS
                .iter()
                .find(|own| own.listener == entry.name && conf_env::same_selector(own.selector, selector))
            {
                change.settings.insert(own.name.to_string(), value.clone());
            } else {
                return Err(format!("{selector} is not a setting a change of {} writes", entry.name));
            }
        }
        if !switched {
            return Err(format!("the change does not name {}'s switch", entry.name));
        }
        Ok(change)
    }
}

/// Lower-case or upper-case hex, as [`moqui_lib::codec::hex_encode`] writes it; none for anything else.
fn hex_decode(text: &str) -> Option<Vec<u8>> {
    if text.is_empty() || !text.len().is_multiple_of(2) {
        return None;
    }
    (0..text.len())
        .step_by(2)
        .map(|at| u8::from_str_radix(text.get(at..at + 2)?, 16).ok())
        .collect()
}

/// The key a change for every member is signed with: SHA-256 over [`SIGNING_LABEL`] and the cluster's shared
/// `cluster-member@tls-key` (its DER, as the cluster port and the SSH channel read it), so only a holder of the cluster
/// material makes one a member takes, and the key is good for nothing else.
///
/// # Errors
///
/// When `cluster-member@tls-key` is not configured, or is not base64.
pub fn signing_key() -> Result<[u8; 32], String> {
    let text = conf_env::setting("cluster-member@tls-key");
    if text.trim().is_empty() || text.ends_with("CHANGEME") {
        return Err("cluster-member@tls-key is not configured".to_string());
    }
    let der = base64::engine::general_purpose::STANDARD
        .decode(text.trim())
        .map_err(|_| "cluster-member@tls-key is not base64".to_string())?;
    let mut hasher = Sha256::new();
    hasher.update(SIGNING_LABEL);
    hasher.update(&der);
    Ok(hasher.finalize().into())
}

/// The change ids a member has applied, the newest [`SEEN_KEPT`]: each change is applied once, however often the
/// cluster delivers it (a sender's retry after a reply was lost).
#[derive(Default)]
pub(super) struct Seen(Mutex<(VecDeque<String>, HashSet<String>)>);

impl Seen {
    /// True the first time `id` is seen, which marks it; false again until it ages out.
    pub(super) fn first(&self, id: &str) -> bool {
        let mut seen = lock(&self.0);
        let (order, known) = &mut *seen;
        if !known.insert(id.to_string()) {
            return false;
        }
        order.push_back(id.to_string());
        while order.len() > SEEN_KEPT {
            if let Some(old) = order.pop_front() {
                known.remove(&old);
            }
        }
        true
    }

    /// Whether `id` was seen, marking nothing.
    pub(super) fn contains(&self, id: &str) -> bool {
        lock(&self.0).1.contains(id)
    }
}

fn seen(factory: &ExecutionContextFactory) -> Arc<Seen> {
    factory.extension(|_| Seen::default())
}

/// Why `allMembers` is refused before the change is checked: from the operator socket (the way back of this server
/// alone, whose access says nothing of the other members), and for the cluster listener, which no change switches.
pub(super) fn refused_before(name: &str, actor: &Actor) -> Option<Refusal> {
    if matches!(actor, Actor::Operator { .. }) {
        return Some(Refusal::new(
            RefusalKind::Invalid,
            "allMembers is not taken from the operator socket: it is this server's own way back, and its access says \
             nothing of the other members. Change each member over its own socket, or use set#Listener's allMembers \
             from a signed-in session",
        ));
    }
    if name.trim().eq_ignore_ascii_case(CLUSTER_LISTENER) {
        return Some(Refusal::new(
            RefusalKind::Invalid,
            "allMembers is refused for the cluster listener: turned off or moved on every member at once it would cut \
             the members off from each other, and from the topic this change travels on. Set cluster-member@listen on \
             each member",
        ));
    }
    None
}

/// Whether `value` of an address setting is one every member can bind: none (each listener's own default), every
/// address (`0.0.0.0`, `::`) or loopback. Any other is one machine's own.
fn address_for_all(value: &str) -> bool {
    let value = value.trim();
    value.is_empty()
        || on_loopback(value)
        || value
            .trim_start_matches('[')
            .trim_end_matches(']')
            .parse::<IpAddr>()
            .is_ok_and(|ip| ip.is_unspecified())
}

/// Why `allMembers` is refused for a change of the listener `name` that writes `settings`, where it is made and where
/// it is received alike: a setting that holds a secret, which a cluster message never carries (none of the settings a
/// change writes is one: switches, ports, addresses and SSH's access); an address other than none, every address or
/// loopback, which is one machine's own (on every other member the bind fails and the old one is kept, and the address
/// kept in its `runtime/.env` leaves it with no way in at its next start); and SSH's switch written false, or its port
/// or address written, while the cluster's transport is SSH (`ssh_transport`), the cluster listener in effect (a
/// service carried on SSH is not the cluster's channel).
pub(super) fn refused_for_all(name: &str, settings: &[(&str, String)], ssh_transport: bool) -> Option<Refusal> {
    if let Some((selector, _)) = settings
        .iter()
        .find(|(selector, _)| conf_env::selector_secret(selector))
    {
        return Some(Refusal::new(
            RefusalKind::Invalid,
            format!("allMembers carries no secret, and {selector} is one: set it on each member"),
        ));
    }
    let is_address = |selector: &str| {
        SWITCHES
            .iter()
            .filter_map(|entry| host_selector(entry.name))
            .any(|host| conf_env::same_selector(host, selector))
    };
    if let Some((selector, value)) = settings
        .iter()
        .find(|(selector, value)| is_address(selector) && !address_for_all(value))
    {
        return Some(Refusal::new(
            RefusalKind::Invalid,
            format!(
                "allMembers takes no address of one machine: {selector} {} is this server's own, which every other \
                 member would keep and fail to bind; set it on each member (only none, every address or loopback goes \
                 to every member)",
                value.trim()
            ),
        ));
    }
    let entry = SSH_SWITCH;
    let cuts = settings.iter().any(|(selector, value)| {
        (conf_env::same_selector(entry.enabled, selector) && value == "false")
            || entry.port().is_some_and(|port| conf_env::same_selector(port, selector))
            || host_selector(entry.name).is_some_and(|host| conf_env::same_selector(host, selector))
    });
    if ssh_transport && name == entry.name && cuts {
        return Some(Refusal::new(
            RefusalKind::Invalid,
            "allMembers is refused for turning SSH off or moving it while the cluster's transport is SSH: the members \
             reach each other over it, so on every member at once it would cut them off from each other and from the \
             topic this change travels on. Change it on each member",
        ));
    }
    None
}

/// Why `allMembers` is refused on `factory` before anything is published: a member of a cluster with no cluster key to
/// sign the change with ([`signing_key`]), which would otherwise send it unsigned for no member to take.
pub(super) fn refused_unsigned(factory: &ExecutionContextFactory) -> Option<Refusal> {
    crate::cluster::instance_id(factory)?;
    let err = signing_key().err()?;
    Some(Refusal::new(
        RefusalKind::Invalid,
        format!(
            "allMembers signs the change with a key derived from the cluster's shared cluster-member@tls-key, and this \
             server has none ({err}): change each member"
        ),
    ))
}

/// Whether `factory`'s members reach each other over SSH: `cluster-member@transport` `ssh`, or a base URL of `ssh://`.
pub(super) fn ssh_transport(factory: &ExecutionContextFactory) -> bool {
    let conf = |selector: &str| {
        factory
            .conf_value(selector)
            .map(|found| found.value.trim().to_string())
            .unwrap_or_default()
    };
    conf("cluster-member@transport").eq_ignore_ascii_case("ssh")
        || conf("cluster-member@base-url")
            .to_ascii_lowercase()
            .starts_with("ssh://")
}

/// This member's clock, in epoch milliseconds.
fn now_ms() -> i64 {
    jiff::Timestamp::now().as_millisecond()
}

/// Publish `change` of the listener `listener` (or its `service`), whose checked settings are `settings`, as `actor`
/// asked, signed, for the other members of `factory`'s cluster, before it is kept here. Never refuses the change (a
/// member with no key to sign with was refused before, [`refused_unsigned`]): what could not be published is said in
/// the answer ([`Published::problem`]), and the change applies here.
pub(super) fn publish(
    factory: &ExecutionContextFactory,
    listener: &str,
    service: Option<&str>,
    settings: &[(&str, String)],
    change: &Change,
    actor: &Actor,
) -> Published {
    let mut published = Published {
        change_id: String::new(),
        members: None,
        problem: None,
        lockout_here_only: change.confirm_lockout,
    };
    let Some(from) = crate::cluster::instance_id(factory) else {
        published.members = Some(0);
        published.problem = Some("this server has not joined a cluster (it wrote no member row)".to_string());
        return published;
    };
    let Some(facade) = factory.entity() else {
        published.problem = Some("this server has no entity facade".to_string());
        return published;
    };
    let key = match signing_key() {
        Ok(key) => key,
        Err(err) => {
            published.problem = Some(format!("there is no cluster key to sign it with: {err}"));
            return published;
        }
    };
    match crate::entity::uuid_v4() {
        Ok(id) => published.change_id = id,
        Err(err) => {
            published.problem = Some(format!("no id could be made for it: {err}"));
            return published;
        }
    }
    let user = match actor {
        Actor::User { username, .. } | Actor::Member { username, .. } => username.clone(),
        Actor::Operator { .. } => actor.who(),
    };
    // a message names who asked; a call with no user signed in still says so, rather than be refused for it
    let user = if user.trim().is_empty() {
        "(no user)".to_string()
    } else {
        user
    };
    let mut message = MemberChange {
        change_id: published.change_id.clone(),
        from: from.clone(),
        issued_at: now_ms(),
        user,
        listener: listener.to_string(),
        service: service.map(str::to_string),
        settings: settings
            .iter()
            .map(|(selector, value)| ((*selector).to_string(), value.clone()))
            .collect(),
        reason: change.reason.trim().to_string(),
        persist: change.persist,
        end_now: change.end_now,
        confirm_public_http: change.confirm_public_http,
        confirm_dependents: change.confirm_dependents,
        signature: String::new(),
    };
    message.sign(&key);
    // its own change, applied here: a transport that brings it back (NOTIFY reaches every member) finds it seen
    seen(factory).first(&published.change_id);
    published.members = match crate::cluster::live_cluster_member_count(factory, &facade) {
        Ok(count) => Some(count.saturating_sub(1)),
        Err(err) => {
            tracing::warn!(
                "listener change {}: the cluster's members were not counted: {err}",
                published.change_id
            );
            None
        }
    };
    let sent = crate::cluster::prepare_message(message.to_json())
        .and_then(|topic| crate::cluster::publish(&facade, crate::notify::LISTENER_CHANGE, &topic));
    match sent {
        Ok(()) => tracing::info!(
            "Listener change {} of {} published to the cluster by {} for its {} other members",
            published.change_id,
            super::subject_of(listener, service),
            actor.who(),
            published
                .members
                .map_or_else(|| "unknown".to_string(), |count| count.to_string())
        ),
        Err(err) => {
            tracing::error!(
                "listener change {} was not published to the cluster: {err}",
                published.change_id
            );
            published.problem = Some(format!("it could not be published: {err}"));
        }
    }
    published
}

/// What a member does with a [`crate::notify::LISTENER_CHANGE`] message that reached it, before it is queued.
#[derive(Debug, PartialEq, Eq)]
pub(super) enum Received {
    /// Applied here before it was published, or applied once already.
    Skip(&'static str),
    /// Not a change this member takes: its shape, its signature, its age.
    Refuse(String),
    /// Signed by this cluster and recent: for the worker.
    Queue(Box<MemberChange>),
}

/// Decide what this member, `own` by its instance id, with the cluster key `key` (none when it has none) and its
/// clock at `now`, does with `body`: its shape, size and characters, then its signature in constant time, then its age,
/// then whether this member made it or applied it already (`seen`, marking nothing). Pure.
pub(super) fn decide(body: &Json, own: &str, key: Option<&[u8]>, now: i64, seen: &Seen) -> Received {
    let message = match MemberChange::from_json(body) {
        Ok(message) => message,
        Err(err) => return Received::Refuse(err),
    };
    let Some(key) = key else {
        return Received::Refuse("this member has no cluster key to check its signature with".to_string());
    };
    if !message.signed_by(key) {
        return Received::Refuse(format!(
            "change {}'s signature is missing or not this cluster's",
            message.change_id
        ));
    }
    let age = now.saturating_sub(message.issued_at);
    if !(-MAX_AHEAD_MS..=MAX_AGE_MS).contains(&age) {
        return Received::Refuse(format!(
            "change {} was made {} s from this member's clock, outside {} s before and {} s after",
            message.change_id,
            -age / 1000,
            MAX_AGE_MS / 1000,
            MAX_AHEAD_MS / 1000
        ));
    }
    if message.from == own {
        return Received::Skip("made here");
    }
    if seen.contains(&message.change_id) {
        return Received::Skip("applied already");
    }
    Received::Queue(Box::new(message))
}

/// The received changes waiting for this member's one worker, in the order they came, and what was refused or dropped
/// before them, counted so a flood of them is logged at a rate it cannot raise.
#[derive(Default)]
struct Inbox {
    state: Mutex<InboxState>,
    refused: AtomicU64,
    dropped: AtomicU64,
}

#[derive(Default)]
struct InboxState {
    queue: VecDeque<MemberChange>,
    /// A worker is draining the queue.
    working: bool,
}

/// What [`Inbox::push`] did with a change.
#[derive(Debug, PartialEq, Eq)]
enum Pushed {
    /// Queued, and no worker drains the queue: start one.
    Start,
    /// Queued for the worker draining it.
    Waits,
    /// Dropped: [`INBOX_MAX`] wait already.
    Full,
}

impl Inbox {
    /// Queue `message` for the worker, unless [`INBOX_MAX`] wait; a queue no worker drains is now the caller's to start.
    fn push(&self, message: MemberChange) -> Pushed {
        let mut state = lock(&self.state);
        if state.queue.len() >= INBOX_MAX {
            return Pushed::Full;
        }
        state.queue.push_back(message);
        if state.working {
            return Pushed::Waits;
        }
        state.working = true;
        Pushed::Start
    }

    /// The next change for the worker; none, and the worker's turn over, when none waits.
    fn next(&self) -> Option<MemberChange> {
        let mut state = lock(&self.state);
        let next = state.queue.pop_front();
        if next.is_none() {
            state.working = false;
        }
        next
    }
}

/// Log one more of `count` (a refusal, a drop), with `why`, at the first and then at each power of two, so a flood is
/// logged a few dozen times however long it lasts; the others go to debug.
fn count_and_log(count: &AtomicU64, what: &str, why: &str) {
    let seen = count.fetch_add(1, Ordering::Relaxed) + 1;
    if seen.is_power_of_two() {
        tracing::warn!("a listener change from the cluster was {what}: {why} ({seen} so far since the start)");
    } else {
        tracing::debug!("a listener change from the cluster was {what}: {why}");
    }
}

/// A listener change for every member that reached this member over the cluster (from [`crate::cluster::apply_remote`],
/// on the receiving transport's request worker), as [`decide`] takes it: refused (logged at a rate a flood cannot
/// raise) for its shape, its signature or its age, skipped when this member made it or applied it already, else
/// queued for the member's worker ([`apply_received`]), so the sender's post is answered at once.
pub fn receive(factory: &Arc<ExecutionContextFactory>, body: &Json) {
    let inbox = factory.extension(|_| Inbox::default());
    let own = crate::cluster::instance_id(factory).unwrap_or_default();
    let key = signing_key().ok();
    let message = match decide(
        body,
        &own,
        key.as_ref().map(<[u8; 32]>::as_slice),
        now_ms(),
        &seen(factory),
    ) {
        Received::Queue(message) => message,
        Received::Skip(why) => {
            tracing::debug!("a listener change from the cluster was not applied again: {why}");
            return;
        }
        Received::Refuse(why) => return count_and_log(&inbox.refused, "refused", &why),
    };
    tracing::info!(
        "Listener change {} of {} by {} on member {} received from the cluster",
        message.change_id,
        super::subject_of(&message.listener, message.service.as_deref()),
        message.user,
        message.from
    );
    let id = message.change_id.clone();
    match inbox.push(*message) {
        Pushed::Start => {}
        Pushed::Waits => return,
        Pushed::Full => {
            return count_and_log(
                &inbox.dropped,
                "dropped",
                &format!("change {id}: {INBOX_MAX} wait already"),
            )
        }
    }
    let (working, draining) = (Arc::clone(factory), Arc::clone(&inbox));
    let spawned = std::thread::Builder::new()
        .name("moqui-listener-member".to_string())
        .spawn(framework_thread(move || work(&working, &draining)));
    if let Err(err) = spawned {
        lock(&inbox.state).working = false;
        tracing::error!("the listener changes from the cluster wait: their worker did not start: {err}");
    }
}

/// The member's worker: each queued change in turn, until none waits.
fn work(factory: &Arc<ExecutionContextFactory>, inbox: &Inbox) {
    while let Some(next) = inbox.next() {
        apply_received(factory, &next);
    }
}

/// Apply a change another member published to this member, on the member's worker: only from a live member of this
/// member's own cluster by its row (a read that fails is logged and audited as such, and the change can come again),
/// once by its id, taken back to a change ([`MemberChange::to_change`]) whose settings must be what the message names
/// and which `allMembers` would not refuse, then made through [`super::change`] as [`Actor::Member`]. Each refusal and
/// the outcome, with where each setting is kept, are logged with the change's id; the change, or its refusal, is
/// audited there.
fn apply_received(factory: &Arc<ExecutionContextFactory>, message: &MemberChange) {
    if factory.is_shutting_down() {
        return;
    }
    let context = factory.new_context();
    let _entered = context.enter();
    let actor = Actor::Member {
        member: message.from.clone(),
        username: message.user.clone(),
    };
    let subject = super::subject_of(&message.listener, message.service.as_deref());
    let asked = message.asked_on();
    let refuse = |code: &str, why: String| {
        super::audit_refused(&subject, &actor, asked, code, &message.reason);
        tracing::error!(
            "Listener change {} from member {} was refused here ({code}): {why}",
            message.change_id,
            message.from
        );
    };
    let member = factory.entity().map_or_else(
        || Err("this member has no entity facade".to_string()),
        |facade| crate::cluster::is_live_cluster_member(factory, &facade, &message.from).map_err(|err| err.to_string()),
    );
    match member {
        Err(err) => {
            return refuse(
                "membershipUnchecked",
                format!("whether {} is a member could not be checked: {err}", message.from),
            )
        }
        Ok(false) => {
            seen(factory).first(&message.change_id);
            return refuse(
                "notMember",
                format!("{} is not a live member of this cluster by its row", message.from),
            );
        }
        Ok(true) => {}
    }
    if !seen(factory).first(&message.change_id) {
        tracing::debug!("listener change {} was applied already", message.change_id);
        return;
    }
    let change = match message.to_change() {
        Ok(change) => change,
        Err(err) => return refuse("invalid", err),
    };
    // what this member writes for it is what the message names, or a member of another version reads it otherwise; and
    // what allMembers refuses where a change is made is refused here too, whoever sent it
    match written(&change) {
        Ok(settings) if same_settings(&settings, &message.settings) => {
            if let Some(refusal) = refused_for_all(&change.name, &settings, ssh_transport(factory)) {
                return refuse("invalid", refusal.message);
            }
        }
        Ok(settings) => {
            return refuse(
                "invalid",
                format!(
                    "it would write {settings:?} here, not the {:?} it names",
                    message.settings
                ),
            )
        }
        // its own refusal (a reason missing to turn it off) is audited by the change below, as any refusal is
        Err(_) => {}
    }
    match super::change(factory, &change, &actor) {
        Ok(answer) => {
            let kept: Vec<String> = answer
                .settings
                .iter()
                .map(|set| format!("{} {}", set.outcome.selector, set.outcome.kept_note()))
                .collect();
            tracing::info!(
                "Listener change {} from member {} applied here: {}{}{}",
                message.change_id,
                message.from,
                answer.message(),
                if kept.is_empty() {
                    String::new()
                } else {
                    format!("; {}", kept.join("; "))
                },
                if answer.notes.is_empty() {
                    String::new()
                } else {
                    format!("; {}", answer.notes.join("; "))
                }
            );
        }
        Err(refusal) => tracing::warn!(
            "Listener change {} from member {} was refused here ({}): {}",
            message.change_id,
            message.from,
            refusal.kind.code(),
            refusal.message
        ),
    }
}

/// Whether the settings a change writes here are those a message names, in order.
fn same_settings(settings: &[(&'static str, String)], named: &[(String, String)]) -> bool {
    settings.len() == named.len()
        && settings
            .iter()
            .zip(named)
            .all(|((selector, value), (named, named_value))| {
                conf_env::same_selector(selector, named) && value == named_value
            })
}

/// What the switched listeners of `rows` are doing, and the carried services `turned` from how they ship, for a
/// member's row ([`SUMMARY_MAX`] characters at most). First each listener that is not off, in the startup report's
/// order ([`SWITCHES`]), as `NAME STATE[ PORT]` (`on`, `failed` or `skipped`, and the port while it is bound), or
/// [`NONE_ON`] when every one is off; a listener this build leaves out is not named, nor one that is no switch's (the
/// cluster port, the edge tunnels). Then each service of `turned` (its name and whether its own switch is on), in
/// [`SUB_SERVICES`] order, as `+name` (on, shipped off) or `-name` (off, shipped on); the caller names only those not
/// as shipped ([`summary`]). All joined by `; `. Compact and stable: it changes only when a listener's state or bound
/// port, or a service's switch, does, never with a time, cause, detail or connections.
#[must_use]
pub fn summary_of(rows: &[ListenerInfo], turned: &[(&str, bool)]) -> String {
    let by_name: BTreeMap<&str, &ListenerInfo> = rows.iter().map(|row| (row.name.as_str(), row)).collect();
    let mut parts: Vec<String> = SWITCHES
        .iter()
        .filter_map(|entry| {
            let row = by_name.get(entry.name)?;
            let word = match row.state {
                State::On(_) => "on",
                State::Failed(_) => "failed",
                State::Skipped(_) => "skipped",
                State::Off(_) | State::NotBuilt => return None,
            };
            let port = row
                .address
                .as_deref()
                .filter(|_| matches!(row.state, State::On(_)))
                .and_then(|address| address.parse::<SocketAddr>().ok())
                .map(|address| format!(" {}", address.port()))
                .unwrap_or_default();
            Some(format!("{} {word}{port}", entry.name))
        })
        .collect();
    if parts.is_empty() {
        parts.push(NONE_ON.to_string());
    }
    let mut services = turned.to_vec();
    services.sort_by_key(|(name, _)| {
        SUB_SERVICES
            .iter()
            .position(|service| service.name == *name)
            .unwrap_or(usize::MAX)
    });
    parts.extend(
        services
            .into_iter()
            .map(|(name, on)| format!("{}{name}", if on { '+' } else { '-' })),
    );
    let summary = parts.join("; ");
    if summary.chars().count() <= SUMMARY_MAX {
        summary
    } else {
        let mut cut: String = summary.chars().take(SUMMARY_MAX - 1).collect();
        cut.push('…');
        cut
    }
}

/// This member's [`summary_of`] its registry's published snapshot ([`super::ListenerControl::listeners`], which never
/// waits on a pass or probes a port) and the carried services its host built whose own switch is not as shipped
/// ([`super::SubService::shipped_on`]: one turned on or off here, or in the conf); none when no listeners run in this
/// process. A service under a switch that is off (MCP under the LLM facade) is named by its own switch, which is what a
/// change for all members writes.
#[must_use]
pub fn summary(factory: &ExecutionContextFactory) -> Option<String> {
    let control = control(factory)?;
    let turned: Vec<(&str, bool)> = SUB_SERVICES
        .iter()
        .filter(|service| super::carried::built(factory, service) == Some(true))
        .filter_map(|service| {
            let on = service.switched_on(factory);
            (on != service.shipped_on()).then_some((service.name, on))
        })
        .collect();
    Some(summary_of(&control.listeners(), &turned))
}

/// The other members of `factory`'s cluster live now by their rows, as a change for all members is published to them
/// (`live_cluster_member_count` less this one): 0 on a lone server (every serving server starts its cluster); none
/// where the cluster never started (no member row, as under `moqui test`) or there is no entity facade, and none,
/// logged, when the rows cannot be read. `get#Listeners` answers it, so Services and ports offers a change for every
/// member only where there are others.
#[must_use]
pub fn other_members(factory: &ExecutionContextFactory) -> Option<usize> {
    crate::cluster::instance_id(factory)?;
    let facade = factory.entity()?;
    match crate::cluster::live_cluster_member_count(factory, &facade) {
        Ok(count) => Some(count.saturating_sub(1)),
        Err(err) => {
            tracing::error!("the cluster's live members were not counted for the listeners: {err}");
            None
        }
    }
}

#[cfg(test)]
#[path = "members_tests.rs"]
mod tests;
