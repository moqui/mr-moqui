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

//! The phone's SIM texts (plans/archive/Comms-Messaging2.md §2): the mobile app as Android's default SMS app, in the phone APK
//! only (moqui-mobile's `sim-sms` feature). The Android parts are this crate's library (`android/`, package
//! `org.moqui.simsms`), merged into the APK only with the feature; Rust reaches them by JNI ([`android`]), and they
//! reach Rust by the `Java_org_moqui_simsms_SimSmsNative_*` exports, in the app's one library.
//!
//! What the crate needs of the app is the [`SimHost`] moqui-mobile implements and installs ([`init`]) from
//! `Native.init`, so a receiver that started the process has it before its first call: the data directory, the
//! outbox, the account's server through the proxy, the shell's page, the links and the Blocked list's copy.
//!
//! The shell's `sim_*` commands are moqui-mobile's, registered in every build; with the feature each calls the function
//! of its name here, with the current account and the page's arguments (a JSON object), and answers what it answers.
//!
//! - [`pdu`]: the MMS PDUs, encoded and decoded here (no outside crate);
//! - [`keys`]: the room keys, exactly as the server's (E.164, `x:<sender>`, `g:<hash of the members>`);
//! - `state.rs`: the state file (the install's id, the sync's account, the queue, the sends in flight);
//! - `queue.rs`, `import.rs`: the texts for the server, live and imported, fed to the outbox a few at a time;
//! - `send.rs`: the server's deliveries taken and sent once, and the phone's own sends;
//! - `share.rs`: the files Android shared into a compose, kept a day under ids the `/sim` link names;
//! - [`phone`]: what the crate asks of its Kotlin (the provider, `SmsManager`, the role), by JNI on Android.
//!
//! Without the host (a test, the desktop) every entry point answers `{unavailable: true}`.

// The JNI half is Android's.
#![cfg_attr(not(target_os = "android"), allow(dead_code))]

#[cfg(target_os = "android")]
pub mod android;
mod entry;
mod import;
pub mod keys;
pub mod pdu;
pub mod phone;
mod queue;
mod send;
mod share;
pub mod state;

use std::path::PathBuf;

use serde_json::Value;
// Tauri is a dependency for the build script (its DEP_TAURI_ANDROID_LIBRARY_PATH, the Android API the library builds
// against), not for its API: named here so it counts as used.
use tauri as _;

pub use entry::{
    acknowledge, delete, host, import, init, lines, notify_resp, on_compose, on_delivered, on_mms_downloaded,
    on_mms_push, on_mms_sent, on_outgoing, on_push, on_push_changed, on_received, on_refresh_screening, on_reply,
    on_sent, on_take, read, role_answered, role_request, send, state, sync_set, thread, threads,
};
pub(crate) use entry::{check_in, Ctx};

/// The outbox kind of the phone's texts posted to the account's server (`/qapps/simIn`, moqui-client's
/// `sync::outbox`): at most 48 KiB of JSON, 20 files and 50 items an operation, one room an operation.
pub const SIM_IN: &str = "sim-in";
/// The outbox kind of a send's answer for the server's delivery (`/qapps/simSent`): sent, failed, uncertain or
/// delivered.
pub const SIM_SENT: &str = "sim-sent";
/// The most `sim-in` operations of an account the crate gives the outbox at a time ([`SimHost::waiting_ops`]); more
/// wait in the crate's queue, so the outbox's 50 always have room for the user's chat sends.
pub const SIM_IN_AT_ONCE: usize = 5;

/// A file of a `sim-in` operation (an MMS's part): kept in the account's store by the host, which names it in the
/// operation's `files` in this order (an item's `files` are indexes into them).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct SimFile {
    /// Its name (the part's `filename` or `Content-Location`, else one made from its type).
    pub name: String,
    /// Its MIME type (`image/jpeg`).
    pub content_type: String,
    pub bytes: Vec<u8>,
}

/// Why an operation was not queued ([`SimHost::queue_op`]).
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum QueueError {
    /// The account's outbox has its 50 operations: the item stays in the crate's queue and goes later.
    Full,
    /// Not taken (the account is not signed in here, a check of the outbox refused it, its server has no SIM sync):
    /// why, for the log.
    Refused(String),
}

/// A post's answer from the account's server ([`SimHost::post`]).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Posted {
    pub status: u16,
    /// The answer's `Content-Type` (a `simFile`'s type); empty when it had none.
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
    /// On an account's Blocked list (the number, or a prefix ending in `*`): a text from it is written but not
    /// notified, its thread under Spam and blocked.
    pub blocked: bool,
    /// An account silences unknown callers (`CallHandlingSetting.silenceUnknown`).
    pub silence_unknown: bool,
}

/// What the crate needs of the app, which moqui-mobile implements (`src/sim.rs`) and installs with [`init`].
pub trait SimHost: Send + Sync {
    /// The app's client directory (`<app data>/client`): the crate keeps its state file under `sim-sms/` there.
    fn data_dir(&self) -> PathBuf;

    /// The accounts signed in here (with a device key), the current one first.
    fn accounts(&self) -> Vec<String>;

    /// Queue an outbox operation of `kind` ([`SIM_IN`] or [`SIM_SENT`]; the host refuses any other) for `account`, with
    /// its `files` kept in the account's store, and wake the sender: the sender and `FlushWorker` post it through the
    /// proxy with the account's device key. [`QueueError::Full`] when the outbox has no room.
    ///
    /// # Errors
    ///
    /// The outbox is full, or the operation was not taken.
    fn queue_op(&self, account: &str, kind: &str, payload: &Value, files: &[SimFile]) -> Result<(), QueueError>;

    /// The operations of `kind` waiting in `account`'s outbox (not yet taken by the server).
    fn waiting_ops(&self, account: &str, kind: &str) -> usize;

    /// A form `POST` to a path of `account`'s server through the client's proxy, with its device key: the SIM's own
    /// transitions only (`/qapps/sim*`, `/qapps/phoneScreening`); the host refuses any other path.
    ///
    /// # Errors
    ///
    /// No answer, or the account is not signed in here.
    fn post(&self, account: &str, path: &str, form: &[(&str, &str)]) -> Result<Posted, String>;

    /// Tell the shell's page something (`what`, a name of letters, and its JSON), when the shell shows; nothing
    /// otherwise. The page hears it as `moqui.sim.told(what, json)`.
    fn tell_page(&self, what: &str, json: &Value);

    /// Keep a link's payload (a compose's numbers and text, `{numbers, text}`) under a nonce for the
    /// `org.moqui.mobile:/sim?nonce=` link that starts `MainActivity`: the nonce, or none for a payload not taken. Taken
    /// once, within two minutes.
    fn keep_link(&self, payload: &Value) -> Option<String>;

    /// What the Blocked list's copy says of `number` (E.164, as the phone made it).
    fn screening(&self, number: &str) -> Screening;

    /// Fetch the Blocked list's copy again from each account's server (`/qapps/phoneScreening`), now; a failure keeps the
    /// copy there was. Makes requests, so never on the main thread.
    fn refresh_screening(&self);

    /// A file the page kept in `account`'s store for a send (`file_save`, by the name it answered): its bytes, the file
    /// left there; none for a name the store does not have.
    fn file_bytes(&self, account: &str, name: &str) -> Option<Vec<u8>>;

    /// That file removed from `account`'s store, once its send was taken (a failure is logged).
    fn remove_file(&self, account: &str, name: &str);

    /// Whether `account`'s server can push this phone (it is registered with a push service, Firebase or UnifiedPush):
    /// without one the phone takes what the desktop sent only at its start, at the front and every 15 minutes, which
    /// the room's line says.
    fn push_service(&self, account: &str) -> bool;
}

#[cfg(test)]
#[path = "tests.rs"]
mod tests;
