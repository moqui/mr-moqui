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

//! The vault in the desktop and mobile apps (plans/archive/Vault-Instances.md §3.5, §3.6, §3.12, V5): the vault crate's
//! `ops::Session` run natively in place of the browser's wasm worker, one session per page (an account's webview, by
//! its label), as a browser has one worker per tab. The app carries its own copy of the module and never takes it from
//! the server; the vault screens call the same ops through the page bridge (`VaultClient.js` finds
//! `moquiDesktop.vault`), and the keys stay in this process. Which page may call is the host's check (only a vault
//! screen's document, `moqui_client_tauri::vault`).
//!
//! What the app adds to the module:
//!
//! - **Locking:** a page's session locks after its idle time with no call but `item_otp`, which a list of codes makes on
//!   a timer (the page's `idleMinutes`, 15 by default, at
//!   most [`MAX_IDLE_MINUTES`]), on the page's Lock, when the page leaves the vault screens, on sign-out, revocation and
//!   removal, when another account becomes current, and on the host's word (the device's sleep or screen lock, the
//!   phone's activity leaving the screen).
//! - **Rollback memory** (decision (d) of §9): the highest key version, revision and member-list hash accepted for each
//!   vault are kept here and handed to the module in place of the page's, and the highest revision seen of each item
//!   ([`seen`]): `item_open` of a lower revision is refused, and `revisions_seen` tells a list's. Never lowered.
//! - **Device memory** (§3.5): on the user's word, the open personal key wrapped for a time the user chooses, at most
//!   [`MAX_MEMORY_MINUTES`] and what the server allows, under a key made of two halves: the device's, in the host's key
//!   store ([`memory`]), and the server record's secret, which the server hands out only while the record is live
//!   ([`server`]). So the memory cannot open once the record ends: at its time, taken off the user's list, the personal
//!   key replaced, or the device's key no longer taken. It also ends on the page's Lock with forget and on sign-out, and
//!   while a session opened from it is open the app asks the server every few minutes and locks when the record ends.

pub mod host;
pub mod memory;
mod seen;
pub mod server;

use std::collections::{HashMap, HashSet};
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, AtomicI64, AtomicU64, Ordering};
use std::sync::{Arc, Mutex, OnceLock};
use std::time::Duration;

use moqui_vault::keys::Key32;
use moqui_vault::ops::Session;
use moqui_vault::personal::device_wrap_key;
use moqui_vault::rng::OsRng;
use moqui_vault::text::hex;
use serde_json::{json, Value};
use zeroize::Zeroizing;

use self::memory::{KeyError, MemoryKeys, Record, KIND_FILE};
use self::server::{MemoryServer, ServerError};
use crate::app::Client;

/// The idle time of a session when the page has not said one, in minutes (§3.6).
pub const DEFAULT_IDLE_MINUTES: i64 = 15;
/// The longest idle time a page may set, in minutes.
pub const MAX_IDLE_MINUTES: i64 = 60;
/// The longest a device remembers the personal key, in minutes; the server may allow less.
pub const MAX_MEMORY_MINUTES: u32 = 24 * 60;
/// How often a session opened from device memory asks the server whether the memory is still live.
pub const MEMORY_CHECK_EVERY: Duration = Duration::from_secs(5 * 60);

/// The ops whose request names a vault's member-list chain and takes the module's `remembered`.
const CHAIN_OPS: [&str; 6] = [
    "chain_verify",
    "key_version_next",
    "vault_key_open",
    "vault_rotate",
    "recovery_open_vault",
    "recovery_rekey",
];

/// The ops that open an item, whose revision (when the page names it) is checked against the highest seen.
const ITEM_OPS: [&str; 3] = ["item_open", "item_summary", "item_otp"];

/// The ops a page makes on a timer, not on the user's word: they do not count as use, so a list of one-time codes left
/// open still locks at the idle time.
const PASSIVE_OPS: [&str; 1] = ["item_otp"];

/// The module's ops that open a key into a session (the personal key, a vault's key): one that succeeds, not passive,
/// marks the session opened now ([`Open::opened`]).
const KEY_OPS: [&str; 9] = [
    "personal_make",
    "personal_open",
    "personal_open_recovery",
    "vault_key_new",
    "vault_key_open",
    "vault_key_password_open",
    "vault_key_generated_open",
    "recovery_open_vault",
    "instance_share_open",
];

/// How [`Vaults::call_as`] finds its session and counts the call.
#[derive(Clone, Copy, Debug)]
pub(crate) struct CallMode {
    /// Only an open session: refused when there is none (a lock came), never one made anew.
    pub(crate) existing: bool,
    /// Not the person's use: the idle clock stays where it was (the host reading its vaults again on its own).
    pub(crate) passive: bool,
}

impl CallMode {
    /// A page's call: its session made when there is none, the call its use.
    pub(crate) const PAGE: CallMode = CallMode {
        existing: false,
        passive: false,
    };
}
/// The module's refusals of a call that needs a key the page's session does not hold (`moqui_vault::ops`).
const LOCKED_REFUSALS: [&str; 2] = ["refused: the personal key is locked", "refused: the vault is locked"];
/// What such a refusal adds when the app locked the page's session on its own (the phone or computer locked, the app
/// left the screen, the idle sweep, sign-out, a memory that ended): the page hears that its vault was locked
/// (`VaultClient.js`), and the vault screens forget what they show.
pub const LOCKED_BY_APP: &str = "(the vault was locked by the app)";

/// A page's open session.
struct Open {
    session: Session,
    /// The last call, epoch millis.
    used: i64,
    /// When it last gained a key by the person's act (made, an op of [`KEY_OPS`], a restore), epoch millis: a sleep
    /// the sweep finds locks only the sessions opened before the sleep ended ([`Vaults::lock_opened_before`]).
    opened: i64,
    /// The device memory it was opened from or made, and when that ends (epoch millis): the session locks then too.
    memory: Option<(String, i64)>,
    /// The host's session only ([`host::HOST_PAGE`]): the open vaults and their items' summaries, dropped with the
    /// session when it locks.
    host: Option<host::Held>,
}

/// A session by account and page (the webview's label).
type Slot = (String, String);

/// What an open from device memory came to.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Restore {
    /// The personal key is open: the module's answer, as `personal_open` gives it, and when the memory ends.
    Opened(Value),
    /// The device remembers no key for the account.
    Nothing,
    /// The memory ended, and is forgotten here, for the reason given.
    Ended(String),
    /// The key store opens the memory key only once the user confirms with the device's lock screen or biometrics,
    /// and they did not.
    NeedsUnlock,
    /// The server could not confirm the memory, or the page locked while it opened: it is kept, and not opened.
    Unconfirmed(String),
    /// The person did not confirm the open in the app's own dialog: it is kept, and not opened.
    Declined,
}

impl Restore {
    /// The answer to the page.
    pub fn to_json(&self) -> Value {
        match self {
            Self::Opened(answer) => json!({ "opened": true, "result": answer }),
            Self::Nothing => json!({ "opened": false, "reason": "none" }),
            Self::Ended(why) => json!({ "opened": false, "reason": "ended", "message": why }),
            Self::NeedsUnlock => json!({ "opened": false, "reason": "unlock" }),
            Self::Unconfirmed(why) => json!({ "opened": false, "reason": "unconfirmed", "message": why }),
            Self::Declined => json!({ "opened": false, "reason": "declined" }),
        }
    }
}

/// The vault sessions of the client's pages, and what the app keeps of the vaults in `vault/` of its directory.
pub struct Vaults {
    dir: PathBuf,
    open: Mutex<HashMap<Slot, Open>>,
    /// Each page's idle time, in millis, as it said.
    idle: Mutex<HashMap<Slot, i64>>,
    /// Each account's lock count: an open from memory that ran across a lock does not leave a session behind.
    locks: Mutex<HashMap<String, u64>>,
    /// The pages whose session the app locked on its own (not the page's Lock): a refusal for a key they no longer
    /// hold says so ([`LOCKED_BY_APP`]), until the page locks or opens its personal key again.
    locked_by_app: Mutex<HashSet<Slot>>,
    /// One device memory change at a time for an account (remember, restore, forget, the sweep).
    memory_locks: Mutex<HashMap<String, Arc<Mutex<()>>>>,
    /// One change of what was seen at a time.
    seen_lock: Mutex<()>,
    keys: OnceLock<Box<dyn MemoryKeys>>,
    /// The sweep's thread was started ([`start`]): once for the client, however often a host starts it.
    sweeping: AtomicBool,
    /// When the sweep began its wait, on the monotonic clock ([`mono_ms`]), or -1 while it works, before it runs, and
    /// once a late wait locked: a wait far past its period ([`SWEEP_LATE`]) means the process was frozen
    /// ([`Vaults::lock_if_sweep_late`]).
    sweep_waiting_since: AtomicI64,
    /// Each load of the host's vaults takes the next number; a load stores only over an older one's (`host::load`).
    pub(crate) load_generation: AtomicU64,
}

/// The time now, epoch millis.
pub fn now_ms() -> i64 {
    crate::sync::outbox::now_ms()
}

fn slot(account: &str, page: &str) -> Slot {
    (account.to_string(), page.to_string())
}

impl Vaults {
    /// The vaults of the client whose directory is `client_dir`.
    pub fn new(client_dir: &Path) -> Self {
        Self {
            dir: client_dir.join("vault"),
            open: Mutex::new(HashMap::new()),
            idle: Mutex::new(HashMap::new()),
            locks: Mutex::new(HashMap::new()),
            locked_by_app: Mutex::new(HashSet::new()),
            memory_locks: Mutex::new(HashMap::new()),
            seen_lock: Mutex::new(()),
            keys: OnceLock::new(),
            sweeping: AtomicBool::new(false),
            sweep_waiting_since: AtomicI64::new(-1),
            load_generation: AtomicU64::new(0),
        }
    }

    /// Lock every session when the sweep's wait has run far past its period ([`SWEEP_LATE`]) on the monotonic clock:
    /// the process was paused while the device ran (a cached process the OS froze while the phone was locked and
    /// unlocked with the CPU awake, a suspended VM, a debugger's stop, heavy swapping). The monotonic clock stands
    /// still while the device sleeps, so a wake is not taken for a freeze: a sleep is the sweep's [`slept`] and the
    /// hosts' notices. A request the OS just woke the process for checks this before it answers from a session, ahead
    /// of the sweep's own check; one freeze locks once (the mark goes until the sweep waits again), so an unlock right
    /// after it stays. It costs an unlock after a freeze. Whether it locked.
    pub fn lock_if_sweep_late(&self) -> bool {
        self.lock_if_sweep_late_at(mono_ms())
    }

    /// [`Self::lock_if_sweep_late`] at the monotonic time `now` ([`mono_ms`]).
    pub(crate) fn lock_if_sweep_late_at(&self, now: i64) -> bool {
        let since = self.sweep_waiting_since.load(Ordering::SeqCst);
        if since < 0 || now.saturating_sub(since) <= SWEEP_LATE.as_millis() as i64 {
            return false;
        }
        if self
            .sweep_waiting_since
            .compare_exchange(since, -1, Ordering::SeqCst, Ordering::SeqCst)
            .is_err()
        {
            return false;
        }
        tracing::info!("The vault's sweep is late (the process was paused): the sessions are locked");
        self.lock_all();
        true
    }

    /// Lock the sessions opened before `cutoff` (epoch millis), every account's: a sleep that ended at `cutoff` locks
    /// what was open through it, never a session the person opened after it. Whether any locked.
    pub fn lock_opened_before(&self, cutoff: i64) -> bool {
        let mut open = moqui_lib::sync::lock(&self.open);
        let gone: Vec<Slot> = open
            .iter()
            .filter(|(_, session)| session.opened < cutoff)
            .map(|(slot, _)| slot.clone())
            .collect();
        for slot in &gone {
            open.remove(slot);
        }
        let accounts: HashSet<String> = gone.iter().map(|(account, _)| account.clone()).collect();
        self.locked_by_app(gone.iter().cloned());
        for account in accounts {
            self.locked(&account);
        }
        !gone.is_empty()
    }

    /// Where the memory keys are kept: set once by the host. With none, device memory is not offered.
    pub fn set_memory_keys(&self, keys: Box<dyn MemoryKeys>) {
        if self.keys.set(keys).is_err() {
            tracing::warn!("The vault's memory key store was set already; the first stays");
        }
    }

    /// Whether the host set the memory key store.
    pub fn has_memory_keys(&self) -> bool {
        self.keys.get().is_some()
    }

    /// How the memory keys are kept, when device memory can be offered here (not in a plain file).
    pub fn memory_kind(&self) -> Option<&'static str> {
        self.keys
            .get()
            .map(|keys| keys.kind())
            .filter(|kind| *kind != KIND_FILE)
    }

    /// The lock that serializes `account`'s device memory changes.
    fn memory_lock(&self, account: &str) -> Arc<Mutex<()>> {
        Arc::clone(
            moqui_lib::sync::lock(&self.memory_locks)
                .entry(account.to_string())
                .or_default(),
        )
    }

    fn lock_count(&self, account: &str) -> u64 {
        moqui_lib::sync::lock(&self.locks).get(account).copied().unwrap_or(0)
    }

    fn locked(&self, account: &str) {
        *moqui_lib::sync::lock(&self.locks)
            .entry(account.to_string())
            .or_insert(0) += 1;
    }

    /// The sessions of `slots` were locked by the app, not by their page.
    fn locked_by_app(&self, slots: impl IntoIterator<Item = Slot>) {
        moqui_lib::sync::lock(&self.locked_by_app).extend(slots);
    }

    /// One call of `account`'s page `page`: an op of the module (`ops::Session`), or the app's own `configure`
    /// (`{idle_minutes}`) and `revisions_seen` (`{vault_id, items: [{item_id, revision}]}`, answering `{older}`).
    ///
    /// # Errors
    ///
    /// The module's refusal, as its text.
    pub fn call(&self, account: &str, page: &str, op: &str, args: Value) -> Result<Value, String> {
        self.call_at(account, page, op, args, now_ms())
    }

    /// [`Self::call`] at the time `now` (epoch millis).
    ///
    /// # Errors
    ///
    /// The module's refusal, as its text.
    pub fn call_at(&self, account: &str, page: &str, op: &str, args: Value, now: i64) -> Result<Value, String> {
        self.call_as(account, page, op, args, now, CallMode::PAGE)
    }

    /// [`Self::call_at`] as `mode` says: whether a session is made when there is none, and whether the call counts as
    /// the person's use (the idle clock).
    pub(crate) fn call_as(
        &self,
        account: &str,
        page: &str,
        op: &str,
        mut args: Value,
        now: i64,
        mode: CallMode,
    ) -> Result<Value, String> {
        if !memory::plain_name(account) || page.is_empty() {
            return Err("not an account id".to_string());
        }
        self.sweep_at(now);
        if !args.is_object() {
            args = json!({});
        }
        match op {
            "configure" => {
                let minutes = args["idle_minutes"]
                    .as_i64()
                    .unwrap_or(DEFAULT_IDLE_MINUTES)
                    .clamp(1, MAX_IDLE_MINUTES);
                moqui_lib::sync::lock(&self.idle).insert(slot(account, page), minutes * 60_000);
                return Ok(json!({ "idle_minutes": minutes }));
            }
            "lock" => {
                self.lock_page(account, page);
                return Ok(json!({ "locked": true }));
            }
            "revisions_seen" => return self.revisions_seen(account, &args),
            _ => {}
        }
        let chain_vault = CHAIN_OPS.contains(&op).then(|| vault_of(&args)).flatten();
        let item = ITEM_OPS.contains(&op).then(|| item_of(&args)).flatten();
        {
            let _seen = moqui_lib::sync::lock(&self.seen_lock);
            let seen = seen::load(&self.dir, account);
            if let Some(kept) = chain_vault.as_ref().and_then(|vault| seen.vaults.get(vault)) {
                // the app's memory, never the page's, which the server's code could have set
                args["remembered"] = kept.clone();
            }
            if let Some((vault, item, revision)) = &item {
                let kept = seen.items.get(vault).and_then(|items| items.get(item)).copied();
                if kept.is_some_and(|kept| kept > *revision) {
                    return Err("refused: an older revision of the item than one already seen".to_string());
                }
            }
        }
        args["op"] = Value::String(op.to_string());
        let request = Zeroizing::new(args.to_string());
        moqui_vault::ops::shapes::scrub(&mut args);
        let answer = {
            let mut open = moqui_lib::sync::lock(&self.open);
            let entry = if mode.existing {
                // a session locked meanwhile is not made again, empty, under the reader's feet
                open.get_mut(&slot(account, page))
                    .ok_or_else(|| "The vault locked while it was read".to_string())?
            } else {
                open.entry(slot(account, page)).or_insert_with(|| Open {
                    session: Session::default(),
                    used: now,
                    opened: now,
                    memory: None,
                    host: None,
                })
            };
            if !mode.passive && !PASSIVE_OPS.contains(&op) {
                entry.used = now;
            }
            let answer = Zeroizing::new(entry.session.call(&request, &mut OsRng));
            if !mode.passive
                && KEY_OPS.contains(&op)
                && serde_json::from_str::<Value>(&answer).is_ok_and(|parsed| parsed["ok"] == Value::Bool(true))
            {
                entry.opened = now;
            }
            if entry.session.personal_key_id().is_some() {
                moqui_lib::sync::lock(&self.locked_by_app).remove(&slot(account, page));
            }
            answer
        };
        let mut parsed: Value = serde_json::from_str(&answer).map_err(|err| err.to_string())?;
        if parsed["ok"] != Value::Bool(true) {
            let error = parsed["error"].as_str().unwrap_or("the vault module failed");
            if LOCKED_REFUSALS.contains(&error)
                && moqui_lib::sync::lock(&self.locked_by_app).contains(&slot(account, page))
            {
                return Err(format!("{error} {LOCKED_BY_APP}"));
            }
            return Err(error.to_string());
        }
        let result = parsed["result"].take();
        if let Some(vault) = chain_vault {
            let remembered = if op == "chain_verify" {
                &result
            } else {
                &result["remembered"]
            };
            if let Some(order) = seen::order(remembered) {
                // read again under the lock: another call may have kept a higher one since, which stays
                self.change_seen(account, |seen| {
                    let kept = seen.vaults.get(&vault).and_then(seen::order);
                    if kept.is_none_or(|kept| order >= kept) {
                        seen.vaults.insert(vault.clone(), remembered.clone());
                    }
                });
            }
        }
        if let Some((vault, item, revision)) = item {
            self.change_seen(account, |seen| seen.raise(&vault, &item, revision));
        }
        Ok(result)
    }

    /// Load what `account` has seen, change it, and keep it, under the one lock.
    fn change_seen(&self, account: &str, change: impl FnOnce(&mut seen::Seen)) {
        let _seen = moqui_lib::sync::lock(&self.seen_lock);
        let mut seen = seen::load(&self.dir, account);
        change(&mut seen);
        if let Err(err) = seen::save(&self.dir, account, &seen) {
            tracing::error!("What this app has seen of a vault was not kept: {err}");
        }
    }

    /// The items of a list whose revision is lower than one seen before (`older`), and the highest of each kept.
    fn revisions_seen(&self, account: &str, args: &Value) -> Result<Value, String> {
        let vault = args["vault_id"]
            .as_str()
            .filter(|id| !id.is_empty())
            .ok_or("vault_id is required")?;
        let _seen = moqui_lib::sync::lock(&self.seen_lock);
        let mut seen = seen::load(&self.dir, account);
        let mut older = Vec::new();
        for row in args["items"].as_array().map(Vec::as_slice).unwrap_or_default() {
            let (Some(id), Some(revision)) = (row["item_id"].as_str(), row["revision"].as_u64()) else {
                continue;
            };
            if seen.item(vault, id).is_some_and(|kept| kept > revision) {
                older.push(Value::String(id.to_string()));
            } else {
                seen.raise(vault, id, revision);
            }
        }
        seen::save(&self.dir, account, &seen)?;
        Ok(json!({ "older": older }))
    }

    /// Lock one page's session: its keys are dropped, which zeroes them.
    pub fn lock_page(&self, account: &str, page: &str) {
        // the lock count moves with the session, under the open sessions' lock: a restore checks it there
        let mut open = moqui_lib::sync::lock(&self.open);
        open.remove(&slot(account, page));
        moqui_lib::sync::lock(&self.locked_by_app).remove(&slot(account, page));
        self.locked(account);
    }

    /// Lock the sessions of the page `page` of any account (the page left the vault screens, or closed).
    pub fn lock_label(&self, page: &str) {
        let mut accounts = Vec::new();
        let mut open = moqui_lib::sync::lock(&self.open);
        open.retain(|(account, label), _| {
            let gone = label == page;
            if gone {
                accounts.push(account.clone());
            }
            !gone
        });
        self.locked_by_app(accounts.iter().map(|account| slot(account, page)));
        for account in accounts {
            self.locked(&account);
        }
    }

    /// The page `page` (a window's webview) is gone: its sessions lock, and what the app kept of it (its idle time,
    /// its marks of a lock by the app) goes with it.
    pub fn page_closed(&self, page: &str) {
        self.lock_label(page);
        moqui_lib::sync::lock(&self.locked_by_app).retain(|(_, label)| label != page);
        moqui_lib::sync::lock(&self.idle).retain(|(_, label), _| label != page);
    }

    /// Lock every session of `account`.
    pub fn lock(&self, account: &str) {
        let mut gone = Vec::new();
        let mut open = moqui_lib::sync::lock(&self.open);
        open.retain(|slot, _| {
            let keep = slot.0 != account;
            if !keep {
                gone.push(slot.clone());
            }
            keep
        });
        self.locked_by_app(gone);
        self.locked(account);
    }

    /// Lock every session (the device locked or slept, the app's pages left the screen).
    pub fn lock_all(&self) {
        let mut open = moqui_lib::sync::lock(&self.open);
        let accounts: Vec<String> = open.keys().map(|(account, _)| account.clone()).collect();
        self.locked_by_app(open.drain().map(|(slot, _)| slot));
        let mut locks = moqui_lib::sync::lock(&self.locks);
        for account in accounts {
            *locks.entry(account).or_insert(0) += 1;
        }
        for count in locks.values_mut() {
            *count += 1;
        }
    }

    /// Lock every session but `account`'s (another account became current).
    pub fn lock_others(&self, account: &str) {
        let mut open = moqui_lib::sync::lock(&self.open);
        let others: Vec<String> = open
            .keys()
            .filter(|(id, _)| id != account)
            .map(|(id, _)| id.clone())
            .collect();
        self.locked_by_app(open.keys().filter(|(id, _)| id != account).cloned().collect::<Vec<_>>());
        open.retain(|(id, _), _| id == account);
        for other in others {
            self.locked(&other);
        }
    }

    /// Whether `account`'s page `page` has its personal key open.
    pub fn is_open(&self, account: &str, page: &str) -> bool {
        moqui_lib::sync::lock(&self.open)
            .get(&slot(account, page))
            .is_some_and(|open| open.session.personal_key_id().is_some())
    }

    /// `account` signed out here, or its device key is no longer taken: its sessions lock and its device memory is
    /// forgotten. The memory's id, for the server's record when it can still be told.
    pub fn signed_out(&self, account: &str) -> Option<String> {
        self.lock(account);
        moqui_lib::sync::lock(&self.idle).retain(|(id, _), _| id != account);
        // signed out, the account's pages know: no mark of the app's lock is kept for them
        moqui_lib::sync::lock(&self.locked_by_app).retain(|(id, _)| id != account);
        self.forget(account)
    }

    /// `account` removed from the device: as [`Self::signed_out`], and what was seen of its vaults goes too.
    pub fn removed(&self, account: &str) -> Option<String> {
        let forgotten = self.signed_out(account);
        let _seen = moqui_lib::sync::lock(&self.seen_lock);
        seen::remove(&self.dir, account);
        forgotten
    }

    /// Forget `account`'s device memory here: its file and its key. The memory's id, for the server's record.
    pub fn forget(&self, account: &str) -> Option<String> {
        let held = self.memory_lock(account);
        let _held = moqui_lib::sync::lock(&held);
        self.forget_held(account)
    }

    /// [`Self::forget`] with the account's memory lock held.
    fn forget_held(&self, account: &str) -> Option<String> {
        let record = memory::load(&self.dir, account);
        if let Err(err) = memory::remove(&self.dir, account) {
            tracing::error!("The vault device memory of {account} was not removed: {err}");
        }
        if let Some(keys) = self.keys.get() {
            if let Err(err) = keys.delete(&memory::entry(account)) {
                tracing::error!("The vault memory key of {account} was not removed from the key store: {err}");
            }
        }
        record.map(|record| record.memory_id)
    }

    /// End what is due at `now`: each device memory past its time (its file and key forgotten, the record read again
    /// under the account's memory lock, so a newer one stays; an account whose lock is held now is left to the next
    /// pass), each session idle past its page's idle time, and each session opened under a memory that has ended.
    pub fn sweep_at(&self, now: i64) {
        for account in memory::accounts(&self.dir) {
            if !memory::load(&self.dir, &account).is_some_and(|record| record.until <= now) {
                continue;
            }
            // an account whose memory is busy (a restore waiting on the person's answer, a remember's round trip) is
            // left to the next pass, so the sweep's idle locks of every account never wait on it
            let held = self.memory_lock(&account);
            let _held = match held.try_lock() {
                Ok(guard) => guard,
                Err(std::sync::TryLockError::Poisoned(poisoned)) => poisoned.into_inner(),
                Err(std::sync::TryLockError::WouldBlock) => continue,
            };
            if memory::load(&self.dir, &account).is_some_and(|record| record.until <= now) {
                tracing::info!("The vault device memory of {account} reached its time and is forgotten");
                self.forget_held(&account);
            }
        }
        let idle = moqui_lib::sync::lock(&self.idle).clone();
        let mut ended = Vec::new();
        let mut open = moqui_lib::sync::lock(&self.open);
        open.retain(|slot, open| {
            let limit = idle.get(slot).copied().unwrap_or(DEFAULT_IDLE_MINUTES * 60_000);
            let keep =
                open.used.saturating_add(limit) > now && open.memory.as_ref().is_none_or(|(_, until)| *until > now);
            if !keep {
                ended.push(slot.clone());
            }
            keep
        });
        self.locked_by_app(ended.iter().cloned());
        for (account, _) in ended {
            self.locked(&account);
        }
    }

    /// The device memories that open sessions came from, by account: what the app asks the server about while they are
    /// open ([`MEMORY_CHECK_EVERY`]).
    pub fn memories_in_use(&self) -> Vec<(String, String)> {
        let mut used: Vec<(String, String)> = moqui_lib::sync::lock(&self.open)
            .iter()
            .filter_map(|((account, _), open)| open.memory.as_ref().map(|(id, _)| (account.clone(), id.clone())))
            .collect();
        used.sort();
        used.dedup();
        used
    }

    /// The server said `account`'s memory `memory_id` is no longer live: the sessions opened from it lock, and it is
    /// forgotten here (when it is still the one kept).
    pub fn memory_ended(&self, account: &str, memory_id: &str) {
        {
            let mut gone = Vec::new();
            let mut open = moqui_lib::sync::lock(&self.open);
            open.retain(|slot, open| {
                let keep = slot.0 != account || open.memory.as_ref().is_none_or(|(memory, _)| memory != memory_id);
                if !keep {
                    gone.push(slot.clone());
                }
                keep
            });
            self.locked_by_app(gone);
            self.locked(account);
        }
        let held = self.memory_lock(account);
        let _held = moqui_lib::sync::lock(&held);
        if memory::load(&self.dir, account).is_some_and(|record| record.memory_id == memory_id) {
            self.forget_held(account);
        }
    }

    /// What the page shows of device memory: whether it can be offered here, how the key is kept, when the account's
    /// memory ends, and whether the page's personal key is open.
    pub fn memory_state_at(&self, account: &str, page: &str, now: i64) -> Value {
        self.sweep_at(now);
        let until = memory::load(&self.dir, account).map(|record| record.until);
        json!({ "available": self.memory_kind().is_some(), "kind": self.memory_kind(), "until": until,
                "open": self.is_open(account, page), "maxMinutes": MAX_MEMORY_MINUTES })
    }

    /// Remember the personal key open in `account`'s page `page` on this device for `minutes`, recorded on its server
    /// as `device_name`. Replaces a memory it had. Answers when it ends.
    ///
    /// # Errors
    ///
    /// Refused with no OS key store, with the personal key locked (or locked while this ran), for minutes out of range,
    /// or when the server or the key store does not take it.
    pub fn remember_at(
        &self,
        account: &str,
        page: &str,
        minutes: u32,
        device_name: &str,
        server: &dyn MemoryServer,
        now: i64,
    ) -> Result<Value, String> {
        if !memory::plain_name(account) {
            return Err("not an account id".to_string());
        }
        let keys = self
            .keys
            .get()
            .filter(|keys| keys.kind() != KIND_FILE)
            .ok_or("This device has no key store to remember the key in")?;
        if minutes == 0 || minutes > MAX_MEMORY_MINUTES {
            return Err(format!("Remember the key for 1 to {MAX_MEMORY_MINUTES} minutes"));
        }
        self.sweep_at(now);
        let held = self.memory_lock(account);
        let _held = moqui_lib::sync::lock(&held);
        let personal_key_id = moqui_lib::sync::lock(&self.open)
            .get(&slot(account, page))
            .and_then(|open| open.session.personal_key_id().map(str::to_string))
            .ok_or("Open your vault key first")?;
        let mut id_bytes = [0_u8; 16];
        moqui_vault::rng::Rng::fill(&mut OsRng, &mut id_bytes);
        let memory_id = hex(&id_bytes);
        let registered = server
            .register(&memory_id, &personal_key_id, device_name, minutes)
            .map_err(|err| err.to_string())?;
        let until = registered.until.min(now.saturating_add(i64::from(minutes) * 60_000));
        let device_key = Key32::random(&mut OsRng);
        let wrap_key = device_wrap_key(&device_key, &registered.secret, &memory_id);
        drop(registered);
        // the page's key, sealed only if it is still the one open: a lock while the server answered leaves nothing
        let sealed = {
            let open = moqui_lib::sync::lock(&self.open);
            open.get(&slot(account, page))
                .filter(|open| open.session.personal_key_id() == Some(personal_key_id.as_str()))
                .map(|open| open.session.device_seal(&memory_id, until, &wrap_key, &mut OsRng))
        };
        let sealed = match sealed {
            Some(Ok(sealed)) => sealed,
            Some(Err(err)) => {
                forget_on(server, &memory_id);
                return Err(err.to_string());
            }
            None => {
                forget_on(server, &memory_id);
                return Err("The vault locked before the key was remembered".to_string());
            }
        };
        let earlier = self.forget_held(account);
        let kept = keys
            .put(&memory::entry(account), &device_key)
            .and_then(|()| memory::save(&self.dir, account, &Record::new(&memory_id, &sealed)));
        if let Err(err) = kept {
            self.forget_held(account);
            forget_on(server, &memory_id);
            return Err(format!("The key was not remembered: {err}"));
        }
        if let Some(earlier) = earlier {
            forget_on(server, &earlier);
        }
        if let Some(open) = moqui_lib::sync::lock(&self.open).get_mut(&slot(account, page)) {
            open.memory = Some((memory_id, until));
        }
        Ok(json!({ "until": until, "kind": keys.kind() }))
    }

    /// Open `account`'s personal key from device memory into its page `page`, with the server's half of the memory's
    /// key, which the server gives only while the memory is live. `signed_in`: whether the account still has its device
    /// key here. `confirm`: the person's consent (the app's own dialog), asked under the account's memory lock once a
    /// memory is kept and before the server is asked, so a memory a remember of another page records meanwhile is never
    /// opened unasked; not asked when nothing is kept or the account is signed out. While it asks, the account's other
    /// device memory changes wait (the sweep passes over the account), so `confirm` must end in bounded time. It answers
    /// the time of the person's yes (the caller's clock), or none: a memory whose time ended by then, or by `now`, is
    /// forgotten and never opened.
    pub fn restore_at(
        &self,
        account: &str,
        page: &str,
        signed_in: bool,
        server: &dyn MemoryServer,
        now: i64,
        confirm: &dyn Fn() -> Option<i64>,
    ) -> Restore {
        if !memory::plain_name(account) || page.is_empty() {
            return Restore::Nothing;
        }
        self.sweep_at(now);
        let held = self.memory_lock(account);
        let _held = moqui_lib::sync::lock(&held);
        let locks_before = self.lock_count(account);
        let Some(record) = memory::load(&self.dir, account) else {
            return Restore::Nothing;
        };
        if !signed_in {
            self.forget_held(account);
            return Restore::Ended("the account is signed out on this device".to_string());
        }
        let ended = |record: &Record, at: i64| {
            (record.until <= at).then(|| {
                tracing::info!("The vault device memory of {account} reached its time and is forgotten");
                self.forget_held(account);
                Restore::Ended("its time ended".to_string())
            })
        };
        if let Some(ended) = ended(&record, now) {
            return ended;
        }
        // the dialog may have been open a while: the memory's time is read again at the person's answer
        let Some(answered) = confirm() else {
            return Restore::Declined;
        };
        let now = now.max(answered);
        if let Some(ended) = ended(&record, now) {
            return ended;
        }
        let secret = match server.check(&record.memory_id) {
            Ok(Some(secret)) => secret,
            Ok(None) => {
                self.forget_held(account);
                return Restore::Ended(
                    "the server no longer has this device's memory (taken off the list, past its time, or the key replaced)"
                        .to_string(),
                );
            }
            Err(ServerError::Revoked) => {
                self.forget_held(account);
                return Restore::Ended("the server no longer takes this device's key".to_string());
            }
            Err(err) => return Restore::Unconfirmed(err.to_string()),
        };
        let Some(keys) = self.keys.get() else {
            return Restore::Unconfirmed("this device has no key store".to_string());
        };
        let device_key = match keys.take(&memory::entry(account)) {
            Ok(Some(key)) => key,
            Ok(None) => {
                self.forget_held(account);
                forget_on(server, &record.memory_id);
                return Restore::Ended("the key store no longer holds the memory key".to_string());
            }
            Err(KeyError::NeedsUnlock) => return Restore::NeedsUnlock,
            Err(KeyError::Failed(err)) => return Restore::Unconfirmed(format!("the key store did not answer: {err}")),
        };
        let wrap_key = device_wrap_key(&device_key, &secret, &record.memory_id);
        drop((device_key, secret));
        let opened = record.sealed().and_then(|sealed| {
            let mut session = Session::default();
            let answer = session
                .device_open(&sealed, &record.memory_id, &wrap_key)
                .map_err(|err| err.to_string())?;
            Ok((session, answer))
        });
        match opened {
            Ok((session, mut answer)) => {
                // the check and the insert under the open sessions' lock, which every lock holds while it counts: a
                // lock between them would leave a session open after it
                let mut open = moqui_lib::sync::lock(&self.open);
                if self.lock_count(account) != locks_before {
                    return Restore::Unconfirmed("the vault was locked while the key opened".to_string());
                }
                answer["until"] = json!(record.until);
                moqui_lib::sync::lock(&self.locked_by_app).remove(&slot(account, page));
                open.insert(
                    slot(account, page),
                    Open {
                        session,
                        used: now,
                        opened: now,
                        memory: Some((record.memory_id.clone(), record.until)),
                        host: None,
                    },
                );
                Restore::Opened(answer)
            }
            Err(err) => {
                tracing::error!("The vault device memory of {account} does not open, and is forgotten: {err}");
                self.forget_held(account);
                forget_on(server, &record.memory_id);
                Restore::Ended("the memory does not open".to_string())
            }
        }
    }
}

/// End `memory_id` on the server; a failure is logged (the record ends at its time all the same).
pub fn forget_on(server: &dyn MemoryServer, memory_id: &str) {
    if let Err(err) = server.forget(memory_id) {
        tracing::info!("The server's record of a vault device memory was not ended: {err}");
    }
}

/// The vault a chain op names: its entries' vault id.
fn vault_of(args: &Value) -> Option<String> {
    args["entries"]
        .as_array()
        .and_then(|entries| entries.first())
        .and_then(|entry| entry["vault_id"].as_str())
        .or_else(|| args["vault_id"].as_str())
        .filter(|id| !id.is_empty())
        .map(str::to_string)
}

/// The vault, item and revision an item op names, when the page gives the revision.
fn item_of(args: &Value) -> Option<(String, String, u64)> {
    let vault = args["vault_id"].as_str().filter(|id| !id.is_empty())?;
    let item = args["item_id"].as_str().filter(|id| !id.is_empty())?;
    let revision = args["revision"].as_u64()?;
    Some((vault.to_string(), item.to_string(), revision))
}

/// The sweep's period.
const SWEEP_EVERY: Duration = Duration::from_secs(30);

/// The monotonic clock in millis since the process's first read: it runs while a process is frozen and stands still
/// while the device sleeps (`Instant`: CLOCK_MONOTONIC on Linux and Android, mach_absolute_time on macOS).
pub(crate) fn mono_ms() -> i64 {
    static ORIGIN: OnceLock<std::time::Instant> = OnceLock::new();
    i64::try_from(ORIGIN.get_or_init(std::time::Instant::now).elapsed().as_millis()).unwrap_or(i64::MAX)
}

/// When a sleep the sweep found ended at the latest, epoch millis, or `None` when there was none: the wait began at
/// `wall_before`, and the wall clock moved `wall` and the monotonic one `monotonic` since. The sleep began after the
/// wait did and lasted the clocks' difference, so it ended no sooner than `wall_before` plus that difference; a
/// session opened before that was open through it (the device was awake at most `monotonic` of the wait, less than
/// the difference), and one opened after it was opened after the wake.
pub(crate) fn sleep_ended_by(wall_before: i64, wall: Option<Duration>, monotonic: Duration) -> Option<i64> {
    if !slept(wall, monotonic) {
        return None;
    }
    let gap = wall?.checked_sub(monotonic)?;
    Some(wall_before.saturating_add(i64::try_from(gap.as_millis()).unwrap_or(i64::MAX)))
}

/// A sweep wait this far past its start is a freeze or a suspension: twice the period, so one tick delayed by load
/// (a busy device, a slow wake-up of the wait) never locks, plus 15 s for a scheduler's worst delay; a frozen cached
/// process stays frozen for minutes, so it is caught. The sweep's work (a memory check's requests) is not counted:
/// the clock starts again at each wait.
const SWEEP_LATE: Duration = Duration::from_secs(2 * 30 + 15);

/// How far the wall clock may run ahead of the monotonic one between two sweeps before it is a sleep.
const SLEEP_GAP: Duration = Duration::from_secs(60);

/// Whether the device slept between two sweeps, by the wall clock moving `wall` and the monotonic one, which stands
/// still while the device sleeps, `monotonic` (macOS, Linux and Android; Windows' counts through a sleep, so there the
/// host's sleep notice is all).
pub(crate) fn slept(wall: Option<Duration>, monotonic: Duration) -> bool {
    wall.and_then(|wall| wall.checked_sub(monotonic))
        .is_some_and(|ahead| ahead > SLEEP_GAP)
}

/// Ask each account's server about the device memories that open sessions came from, and lock those that ended.
fn check_memories(client: &Client) {
    for (account, memory_id) in client.vault().memories_in_use() {
        let Some((record, Some(key))) = client.account(&account) else {
            client.vault().memory_ended(&account, &memory_id);
            continue;
        };
        let server = server::RestMemoryServer {
            server: &record.server,
            key: &key,
        };
        match server.check(&memory_id) {
            Ok(Some(_)) => {}
            Ok(None) | Err(ServerError::Revoked) => {
                tracing::info!("The vault device memory of {account} ended on the server: its sessions lock");
                client.vault().memory_ended(&account, &memory_id);
            }
            Err(err) => tracing::info!("The vault device memory of {account} was not checked: {err}"),
        }
    }
}

/// Sweep the client's vaults every half minute, on a thread of its own, until the client is shut down: a memory ends at
/// its time, an idle session locks, whether or not a page calls, and every [`MEMORY_CHECK_EVERY`] the memories open
/// sessions came from are checked with their servers. A sleep of the device locks every session (§3.6), as the clocks
/// tell it; the hosts also lock on the OS's own notices.
pub fn start(client: &Arc<Client>) {
    if client.vault().sweeping.swap(true, Ordering::SeqCst) {
        return;
    }
    let client = Arc::clone(client);
    let started = std::thread::Builder::new()
        .name("client-vault".to_string())
        .spawn(move || {
            let mut checked = std::time::Instant::now();
            loop {
                let (wall_before, before, wall_before_ms) =
                    (std::time::SystemTime::now(), std::time::Instant::now(), now_ms());
                client.vault().sweep_waiting_since.store(mono_ms(), Ordering::SeqCst);
                if client.wait_stopped(SWEEP_EVERY) {
                    client.vault().lock_all();
                    return;
                }
                // a sleep locks what was open through it, not a session opened since the wake (the wait ends up to
                // its period after the wake, the monotonic clock having stood still)
                if let Some(cutoff) = sleep_ended_by(
                    wall_before_ms,
                    std::time::SystemTime::now().duration_since(wall_before).ok(),
                    before.elapsed(),
                ) {
                    if client.vault().lock_opened_before(cutoff) {
                        tracing::info!("The device slept: the vault sessions open through it are locked");
                    }
                }
                // late on the monotonic clock: the process was paused (its clock ran, its threads did not)
                client.vault().lock_if_sweep_late();
                client.vault().sweep_waiting_since.store(-1, Ordering::SeqCst);
                client.vault().sweep_at(now_ms());
                if checked.elapsed() >= MEMORY_CHECK_EVERY {
                    checked = std::time::Instant::now();
                    check_memories(&client);
                }
            }
        });
    if let Err(err) = started {
        tracing::error!("The vault's sweep did not start: {err}");
    }
}

#[cfg(test)]
#[path = "tests.rs"]
mod tests;
