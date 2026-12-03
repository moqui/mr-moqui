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

//! The default phone app (plans/Comms-Messaging2.md §3): the mobile app as Android's default dialer (`ROLE_DIALER`), in
//! the phone APK only (moqui-mobile's `sim-dialer` feature): carrier calls on the crate's native call screen through an
//! `InCallService`, the line per call, one call log merged from the phone's and the server's, and a
//! `CallScreeningService` that reads the Blocked list's copy. The Android parts are this crate's library (`android/`,
//! package `org.moqui.simdialer`), merged only with the feature; Rust reaches them by JNI ([`android`]), and they reach
//! Rust by the `Java_org_moqui_simdialer_SimDialerNative_*` exports, in the app's one library.
//!
//! What the crate needs of the app is the [`SimHost`] moqui-mobile implements and installs ([`init`]) from
//! `Native.init`. The Blocked list's copy and its rules are moqui-mobile's (`src/screening.rs`), so a build with the
//! texts alone has them too.
//!
//! The shell's `sim_dial`, `sim_call_log`, `sim_lines` and `sim_role_request` (`{role: "dialer"}`) are moqui-mobile's
//! commands; with the feature each calls the function of its name here, with the current account and the page's
//! arguments (a JSON object).
//!
//! This is the scaffolding (S0): every entry point is here, answering `{unavailable: true}` until the dialer (D) fills
//! them: the line's default (`line.rs`), the merged log (`log.rs`) and the Kotlin of `android/`.

// The JNI half is Android's.
#![cfg_attr(not(target_os = "android"), allow(dead_code))]

#[cfg(target_os = "android")]
pub mod android;

use std::path::PathBuf;
use std::sync::{Arc, OnceLock};

use serde_json::{json, Value};
// Tauri is a dependency for the build script (its DEP_TAURI_ANDROID_LIBRARY_PATH, the Android API the library builds
// against), not for its API: named here so it counts as used.
use tauri as _;

/// A post's answer from the account's server ([`SimHost::post`]).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Posted {
    pub status: u16,
    /// The answer's `Content-Type`; empty when it had none.
    pub content_type: String,
    pub body: Vec<u8>,
}

impl Posted {
    /// Whether the server took it (2xx).
    #[must_use]
    pub fn ok(&self) -> bool {
        (200..300).contains(&self.status)
    }

    /// The answer's JSON; null for one that is not JSON.
    #[must_use]
    pub fn json(&self) -> Value {
        serde_json::from_slice(&self.body).unwrap_or(Value::Null)
    }
}

/// What the Blocked list's copy on the phone says of a number ([`SimHost::screening`]): every signed-in account's list
/// applies.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub struct Screening {
    /// On an account's Blocked list (the number, or a prefix ending in `*`): the call is refused and kept in the log
    /// as blocked.
    pub blocked: bool,
    /// An account silences unknown callers: a number in no contact and not in the log of the last 90 days rings
    /// silently.
    pub silence_unknown: bool,
}

/// What the crate needs of the app, which moqui-mobile implements (`src/sim.rs`) and installs with [`init`].
pub trait SimHost: Send + Sync {
    /// The app's client directory (`<app data>/client`): the crate keeps its own files under `sim-dialer/` there.
    fn data_dir(&self) -> PathBuf;

    /// The accounts signed in here (with a device key), the current one first.
    fn accounts(&self) -> Vec<String>;

    /// A form `POST` to a path of `account`'s server through the client's proxy, with its device key: the SIM's own
    /// transitions only (`/qapps/sim*`, `/qapps/phoneScreening`); the host refuses any other path.
    ///
    /// # Errors
    ///
    /// No answer, or the account is not signed in here.
    fn post(&self, account: &str, path: &str, form: &[(&str, &str)]) -> Result<Posted, String>;

    /// Tell the shell's page something (`simCall`: a carrier call's state for its call bar), when the shell shows;
    /// nothing otherwise. The page hears it as `moqui.sim.told(what, json)`.
    fn tell_page(&self, what: &str, json: &Value);

    /// A number the role's `DIAL` intent handed over (`SimDialActivity`), kept under a nonce for the existing
    /// `org.moqui.mobile:/dial?nonce=` link to the shell's Dialer: the nonce, or none for no number.
    fn dial_link(&self, number: &str) -> Option<String>;

    /// What the Blocked list's copy says of `number` (E.164, as the phone made it). Read within the screening's five
    /// seconds: never a request.
    fn screening(&self, number: &str) -> Screening;

    /// Fetch the Blocked list's copy again from each account's server (`/qapps/phoneScreening`), now; a failure keeps the
    /// copy there was. Makes requests, so never on the main thread.
    fn refresh_screening(&self);
}

/// The host, once moqui-mobile installed it.
static HOST: OnceLock<Arc<dyn SimHost>> = OnceLock::new();

/// Install the app's host (moqui-mobile's `Native.init` and the app's setup): the first one stays.
pub fn init(host: Arc<dyn SimHost>) {
    if HOST.set(host).is_err() {
        log::debug!("Phone app: the host was installed already");
    }
}

/// The host, when it is installed.
pub fn host() -> Option<Arc<dyn SimHost>> {
    HOST.get().cloned()
}

/// The answer of an entry point not built yet.
fn not_yet() -> Result<Value, String> {
    Ok(json!({ "unavailable": true }))
}

/// `sim_state`'s `dialer`: `{built, held}` (`held`: the app is the default phone app).
#[must_use]
pub fn state(account: Option<&str>) -> Value {
    let _ = account;
    // TODO(D): RoleManager.isRoleHeld(ROLE_DIALER) (SimRole.kt)
    json!({ "built": true, "held": false })
}

/// `sim_role_request` with `{role: "dialer"}`: the app's dialog first, then Android's role dialog, then the role's
/// permissions not granted with it; waits for the person's answer. `{state: held | refused | cancelled}`.
///
/// # Errors
///
/// The native code failed.
pub fn role_request(account: Option<&str>, args: &Value) -> Result<Value, String> {
    let _ = (account, args);
    // TODO(D): SimRole.request (its dialog, then RoleManager.createRequestRoleIntent(ROLE_DIALER))
    not_yet()
}

/// `sim_lines`: the SIMs the Dialer offers, `[{subId, slot, carrier, number, countryIso}]`.
///
/// # Errors
///
/// The native code failed.
pub fn lines(account: Option<&str>, args: &Value) -> Result<Value, String> {
    let _ = (account, args);
    // TODO(D): TelecomManager.getCallCapablePhoneAccounts and the subscriptions (SimCalls.kt)
    not_yet()
}

/// `sim_dial`: a Call of the Dialer, `{number, line}`, the host's first: `{state: placed}` (on a SIM, or an emergency
/// number, which always goes to the carrier) or `{state: goOn}` (the page places its provider or Moqui call as now).
///
/// # Errors
///
/// The native code failed.
pub fn dial(account: Option<&str>, args: &Value) -> Result<Value, String> {
    let _ = (account, args);
    // TODO(D): SimCalls.place (the emergency check first), line.rs
    not_yet()
}

/// `sim_call_log`: the Dialer's Recents, `{serverCalls, before, limit}`, the server's `find#Calls` page merged with the
/// phone's `CallLog` rows before the same time (log.rs): `{calls, before}`.
///
/// # Errors
///
/// The native code failed.
pub fn call_log(account: Option<&str>, args: &Value) -> Result<Value, String> {
    let _ = (account, args);
    // TODO(D): CallLog.Calls through SimCalls.kt, merged by log.rs
    not_yet()
}

#[cfg(test)]
#[path = "tests.rs"]
mod tests;
