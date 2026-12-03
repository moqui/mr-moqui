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

//! Security events for alerts to a channel outside the server (plans/archive/Sealed-Secrets.md §3.12, S15;
//! docs/security/Incident-Response.md).
//!
//! Each event is a warning on the `moqui::security::event` log target and, with telemetry on, one on the
//! `moqui.security.events` counter, labelled by `moqui.security.event`. Failed sign-ins and reads of encrypted fields
//! are counters of their own. The shipped alert rules `security-events`, `security-signin-failures` and
//! `security-decrypt-rate` (`tools/report/`) watch the counters; a copy of each with an email or webhook contact point
//! tells someone outside the server, so a compromised server cannot silence what it already sent.

use moqui_lib::object::{Value, ValueMap};

/// The counter of security events, labelled by [`EVENT`].
pub const EVENTS: &str = "moqui.security.events";
/// The counter of failed sign-ins of an account, by any path that counts one, labelled by `moqui.user.id`.
pub const SIGNIN_FAILURES: &str = "moqui.security.signin_failures";
/// The counter of reads of encrypted fields that the decrypt log writes line by line, labelled by [`READER`].
pub const DECRYPTS: &str = "moqui.security.decrypts";
/// The label of who read: a user id, `job:<name>` for a job with no user, or `(none)`.
pub const READER: &str = "moqui.security.reader";
/// The label of an event's kind.
pub const EVENT: &str = "moqui.security.event";

/// A membership in a privileged group, or in a group granting a sealed permission, was added or changed.
pub const PRIVILEGED_MEMBER: &str = "privileged_member";
/// A component was deployed.
pub const DEPLOY: &str = "component_deploy";
/// `revoke#AllAccess` ended every credential.
pub const REVOKE_ALL: &str = "revoke_all_access";
/// The server was sealed (`moqui operator seal`).
pub const SEAL: &str = "seal";
/// The server was unsealed.
pub const UNSEAL: &str = "unseal";
/// A key of the keyring was rotated (`moqui operator rotate`).
pub const ROTATION: &str = "key_rotation";
/// An operator accepted a reset of the keyring (`moqui operator keyring-reset --accept`).
pub const KEYRING_RESET: &str = "keyring_reset";

/// Record one security event of `event` (one of the constants here), with a detail for the log line that names no
/// secret.
pub fn note(event: &str, detail: &str) {
    tracing::warn!(target: "moqui::security::event", event, "Security event {event}: {detail}");
    let mut attributes = ValueMap::default();
    attributes.insert(EVENT.to_string(), Value::string(event));
    if let Some(telemetry) = crate::telemetry::current() {
        telemetry.add_counter(EVENTS, 1, attributes);
    }
}

/// The counter of failed credentials of machine peers, labelled by `moqui.peer.kind` and `moqui.peer.id`.
pub const PEER_FAILURES: &str = "moqui.security.peer_failures";

/// Record a failed credential of the machine peer `id` of `kind` (a remote system, a PASS client): counted by peer,
/// never toward an account's lock (plans/archive/Sealed-Secrets.md §3.6).
pub fn note_peer_failure(kind: &str, id: &str) {
    let mut attributes = ValueMap::default();
    attributes.insert("moqui.peer.kind".to_string(), Value::string(kind));
    attributes.insert("moqui.peer.id".to_string(), Value::string(id));
    if let Some(telemetry) = crate::telemetry::current() {
        telemetry.add_counter(PEER_FAILURES, 1, attributes);
    }
}

/// Record a failed sign-in of the account `user_id`, on any path that counts one toward its lock: the alert of failed
/// sign-ins of one account across protocols reads the counter by account.
pub fn note_signin_failure(user_id: &str) {
    if user_id.is_empty() {
        return;
    }
    let mut attributes = ValueMap::default();
    attributes.insert("moqui.user.id".to_string(), Value::string(user_id));
    if let Some(telemetry) = crate::telemetry::current() {
        telemetry.add_counter(SIGNIN_FAILURES, 1, attributes);
    }
}

/// Record a read of an encrypted field that the decrypt log writes a line for, by `reader` (a user id, `job:<name>` or
/// `(none)`): the alert of a decrypt rate above a server's normal reads the counter by reader (plans/archive/Sealed-Secrets.md
/// §3.12). A field read on a hot path (`audit="count"`) is not counted here.
pub fn note_decrypt(reader: &str) {
    #[cfg(test)]
    NOTED.with(|noted| noted.borrow_mut().push((DECRYPTS, reader.to_string())));
    let mut attributes = ValueMap::default();
    attributes.insert(READER.to_string(), Value::string(reader));
    if let Some(telemetry) = crate::telemetry::current() {
        telemetry.add_counter(DECRYPTS, 1, attributes);
    }
}

#[cfg(test)]
thread_local! {
    /// The counters this thread added, by name and label, for a test to read.
    pub(crate) static NOTED: std::cell::RefCell<Vec<(&'static str, String)>> = const { std::cell::RefCell::new(Vec::new()) };
}
