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
//!
//! Two more kinds of line are for reading what happened, and start no alert: each sign-in attempt, on
//! `moqui::security::signin` ([`note_sign_in`]), and each request a defence refused, on `moqui::security::refused`
//! ([`note_refusal`]), so many a minute from one client.

use std::collections::HashMap;
use std::sync::{Mutex, OnceLock};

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

/// How a sign-in attempt ended.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum SignInResult {
    SignedIn,
    /// The password was right, and the second factor's code is asked for: nobody is signed in yet.
    CodeAsked,
    Refused,
}

/// A sign-in attempt, for [`note_sign_in`]: no password, code or key is in it.
#[derive(Clone, Copy, Debug)]
pub struct SignIn<'a> {
    pub result: SignInResult,
    /// The credential tried: `password`, `code`, `login key`...
    pub method: &'a str,
    /// The second factor's part in it: `none`, `asked`, `code`, or the provider's own.
    pub factor: &'a str,
    /// The name as it was given, of an account or not; empty when the credential gives none (a key).
    pub username: &'a str,
    pub user_id: &'a str,
    /// The client's address, empty with none.
    pub address: &'a str,
    /// A credential a program sends with each request: a success of the same user, method and address is one line a
    /// minute. A refusal is always a line.
    pub each_request: bool,
}

/// The characters of a name a sign-in line keeps.
const NAME_KEPT: usize = 100;

/// Log a sign-in attempt (ASVS 16.3.1): its result, method, second factor, name, account and address. A name is logged as
/// it was given, unknown ones too, quoted and with its control characters escaped.
pub fn note_sign_in(attempt: &SignIn<'_>) {
    let mut left_out = 0;
    if attempt.each_request && attempt.result == SignInResult::SignedIn {
        let key = format!("{}|{}|{}", attempt.method, attempt.user_id, attempt.address);
        match limiter(&SIGN_INS).take(&key, 1, std::time::Instant::now()) {
            Some(before) => left_out = before,
            None => return,
        }
    }
    let name: String = attempt.username.chars().take(NAME_KEPT).collect();
    let result = match attempt.result {
        SignInResult::SignedIn => "signed in",
        SignInResult::CodeAsked => "second factor asked",
        SignInResult::Refused => "refused",
    };
    tracing::info!(
        target: "moqui::security::signin",
        "Sign-in {result}: method {}, factor {}, name {name:?}, user {}, from {}{}",
        attempt.method,
        attempt.factor,
        or_none(attempt.user_id),
        or_none(attempt.address),
        also(left_out)
    );
}

/// The counter of requests a defence refused, labelled by [`REFUSAL`].
pub const REFUSALS: &str = "moqui.security.refusals";
/// The label of a refusal's kind.
pub const REFUSAL: &str = "moqui.security.refusal";

/// A write without the session's anti-forgery token.
pub const REFUSED_CSRF: &str = "csrf";
/// A write by a GET that another site started.
pub const REFUSED_CROSS_SITE: &str = "cross_site";
/// A request with an `Origin` the server does not list.
pub const REFUSED_ORIGIN: &str = "origin";
/// Web protection: a deny rule, a ban or a rate limit.
pub const REFUSED_PROTECTION: &str = "web_protection";

/// The refusals of one kind from one client logged a minute; the next minute's first line says how many more there were.
const REFUSALS_LOGGED: u32 = 5;

/// Log a request a defence refused (ASVS 16.3.3), `kind` one of the constants here and `detail` what it asked for with no
/// secret, and count it. A flood from one client is a few lines a minute.
pub fn note_refusal(kind: &'static str, address: &str, detail: &str) {
    if let Some(telemetry) = crate::telemetry::current() {
        let mut attributes = ValueMap::default();
        attributes.insert(REFUSAL.to_string(), Value::string(kind));
        telemetry.add_counter(REFUSALS, 1, attributes);
    }
    let key = format!("{kind}|{}", client_of(address));
    let Some(left_out) = limiter(&REFUSED).take(&key, REFUSALS_LOGGED, std::time::Instant::now()) else {
        return;
    };
    tracing::warn!(
        target: "moqui::security::refused",
        "Request refused ({kind}) from {}: {detail}{}",
        or_none(address),
        also(left_out)
    );
}

/// The client an address stands for: an IPv6 one's /64, which one client holds.
fn client_of(address: &str) -> String {
    match address.parse::<std::net::IpAddr>().map(|address| address.to_canonical()) {
        Ok(std::net::IpAddr::V6(v6)) => format!("{:?}", &v6.segments()[..4]),
        _ => address.to_string(),
    }
}

fn or_none(text: &str) -> &str {
    if text.is_empty() {
        "(none)"
    } else {
        text
    }
}

fn also(left_out: u64) -> String {
    if left_out == 0 {
        String::new()
    } else {
        format!(" (and {left_out} more like it since the last line)")
    }
}

static SIGN_INS: OnceLock<LineLimiter> = OnceLock::new();
static REFUSED: OnceLock<LineLimiter> = OnceLock::new();

fn limiter(slot: &'static OnceLock<LineLimiter>) -> &'static LineLimiter {
    slot.get_or_init(LineLimiter::default)
}

/// The keys a [`LineLimiter`] holds before those of earlier minutes go.
const LIMITER_KEYS: usize = 4096;
/// The key every client past [`LIMITER_KEYS`] shares, so a flood from many addresses is bounded too.
const OVERFLOW: &str = "";

/// How many lines each key wrote in its minute, and how many it left out.
#[derive(Default)]
struct LineLimiter {
    keys: Mutex<HashMap<String, Written>>,
}

struct Written {
    since: std::time::Instant,
    lines: u32,
    left_out: u64,
}

impl LineLimiter {
    /// Whether `key` may write a line at `now`, `limit` of them a minute: the lines left out since its last one, or `None`
    /// to leave this one out.
    fn take(&self, key: &str, limit: u32, now: std::time::Instant) -> Option<u64> {
        const MINUTE: std::time::Duration = std::time::Duration::from_secs(60);
        let over = |written: &Written| now.saturating_duration_since(written.since) >= MINUTE;
        let mut keys = moqui_lib::sync::lock(&self.keys);
        if keys.len() >= LIMITER_KEYS && !keys.contains_key(key) {
            keys.retain(|_, written| !over(written));
        }
        let key = if keys.len() >= LIMITER_KEYS && !keys.contains_key(key) {
            OVERFLOW
        } else {
            key
        };
        let written = keys.entry(key.to_string()).or_insert(Written {
            since: now,
            lines: 0,
            left_out: 0,
        });
        if over(written) {
            written.since = now;
            written.lines = 0;
        }
        if written.lines >= limit {
            written.left_out += 1;
            return None;
        }
        written.lines += 1;
        Some(std::mem::take(&mut written.left_out))
    }
}

#[cfg(test)]
thread_local! {
    /// The counters this thread added, by name and label, for a test to read.
    pub(crate) static NOTED: std::cell::RefCell<Vec<(&'static str, String)>> = const { std::cell::RefCell::new(Vec::new()) };
}

#[cfg(test)]
#[path = "security_events_tests.rs"]
mod tests;
