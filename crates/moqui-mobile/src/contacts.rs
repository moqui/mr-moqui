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

//! The phone's contacts sync with the server's CardDAV books (plans/archive/Comms-Messaging2.md §4), the part that is the app's
//! Rust: turning it on and off for an account, its state for the shell's phone check, and the network part of each sync,
//! which the Kotlin sync adapter (`gen/android/.../ContactsSync.kt`) asks for through JNI (`Native.contactsSync`) and
//! answers with `moqui_client::carddav` ([`sync`]).
//!
//! - **On** ([`enable`]): only for an account whose server has contact books (`server.features.contacts`, its client
//!   config); the contacts permissions asked with the app's reason (`ContactsSync.ask`), and a refusal makes nothing; a
//!   `carddav` app password of this device made by the server (`/qapps/contactsAppPassword`, which wants a recent sign-in:
//!   the page re-authenticates and asks again), kept in the key store as `<account>.carddav` ([`Credentials`]), never in
//!   Android's AccountManager; then the Android account, its automatic and periodic syncs and a first sync.
//! - **Off** ([`disable`]): the password revoked on the server, the key store's entry deleted and the Android account
//!   removed, which takes its raw contacts and groups with it. A sign-out does the last two with no request
//!   ([`forget`]): the server ends the password with the device key.
//! - **The one-time offer** after a sign-in ([`ContactsOffers`], `contacts.json` of the client's directory): once per
//!   account until it signs out.

// The sync adapter and the phone's account are Android's; the rules are tested on the desktop.
#![cfg_attr(not(target_os = "android"), allow(dead_code))]

use std::collections::BTreeSet;
use std::path::{Path, PathBuf};

use moqui_client::carddav::Credentials;
use moqui_client::keys::Keys;
use serde_json::{json, Value};

use crate::calls::{Asked, Poster};

/// The periodic sync's interval while a push service reaches the app: a server change comes by push.
pub(crate) const PERIOD_PUSHED_S: u32 = 3600;
/// The periodic sync's interval without one: Android's least.
pub(crate) const PERIOD_UNPUSHED_S: u32 = 900;

/// The server's path that makes the account's contacts password for this device.
pub(crate) const PASSWORD_PATH: &str = "/qapps/contactsAppPassword";
/// The server's path that revokes it.
pub(crate) const REVOKE_PATH: &str = "/qapps/revokeContactsAppPassword";

/// What the phone does for the sync: Android's side (`ContactsSync.kt`), a fake in the tests.
pub(crate) trait Phone {
    /// The contacts permissions (read and write), asked after the app's dialog that says why when they are not given;
    /// whether both are given. Waits for the person's answer.
    fn ask(&self) -> bool;
    /// The Android account of `account`, named `name`, made (or kept), syncing automatically, periodically every
    /// `period` seconds and once now; whether Android took it.
    fn add_account(&self, account: &str, name: &str, period: u32) -> bool;
    /// The Android account of `account` removed, with its raw contacts and groups.
    fn remove_account(&self, account: &str);
}

/// How turning the sync on went, for the page.
#[derive(Debug, PartialEq, Eq)]
pub(crate) enum Enabled {
    /// On: the password kept and the account made.
    On,
    /// The server has no contact books (no mr-mantle): nothing is offered.
    Unavailable,
    /// The person did not allow the contacts: nothing made.
    PermissionDenied,
    /// The server wants a recent sign-in: the page re-authenticates (`moqui.reauth.confirm`) and asks once more.
    ReauthRequired,
    /// The server refused, with its reason.
    Refused(String),
}

impl Enabled {
    /// The page's answer: `{state}` (`on`, `unavailable`, `permissionDenied`, `reauthRequired`, `refused` with `reason`).
    pub(crate) fn to_json(&self) -> Value {
        match self {
            Self::On => json!({"state": "on"}),
            Self::Unavailable => json!({"state": "unavailable"}),
            Self::PermissionDenied => json!({"state": "permissionDenied"}),
            Self::ReauthRequired => json!({"state": "reauthRequired"}),
            Self::Refused(reason) => json!({"state": "refused", "reason": reason}),
        }
    }
}

/// The Android account's name of an MR Moqui account: `username@host` (with its port when it has one).
pub(crate) fn account_name(username: &str, server: &str) -> String {
    let host = tauri::Url::parse(server)
        .ok()
        .and_then(|url| {
            let host = url.host_str()?.to_string();
            Some(match url.port() {
                Some(port) => format!("{host}:{port}"),
                None => host,
            })
        })
        .unwrap_or_else(|| server.to_string());
    format!("{username}@{host}")
}

/// The periodic sync's interval: an hour while a push service reaches the app (its registration with the account's
/// server), else 15 minutes.
pub(crate) fn period(push_registered: bool) -> u32 {
    if push_registered {
        PERIOD_PUSHED_S
    } else {
        PERIOD_UNPUSHED_S
    }
}

/// The credentials in the server's answer to [`PASSWORD_PATH`]; none when a field is missing.
pub(crate) fn credentials_of(answer: &Value) -> Option<Credentials> {
    let text = |name: &str| {
        answer[name]
            .as_str()
            .map(str::trim)
            .filter(|value| !value.is_empty())
            .map(str::to_string)
    };
    Some(Credentials {
        app_password_id: text("appPasswordId")?,
        password: text("password")?,
        username: text("username")?,
        address_books_url: text("addressBooksUrl")?,
    })
}

/// Turn the sync on for `asked`'s account: `contacts_url` its server's contact books (its client config's
/// `server.features.contacts`), `kept` the credentials it has (whose password the new one replaces). The new
/// credentials are kept in `keys` before the Android account is made; when Android does not take the account they are
/// forgotten and the password revoked again.
///
/// # Errors
///
/// A request that failed, or an answer that is not one.
pub(crate) fn enable(
    contacts_url: Option<&str>,
    keys: &Keys,
    asked: &Asked,
    period: u32,
    phone: &dyn Phone,
    poster: &dyn Poster,
) -> Result<Enabled, String> {
    // a server without contact books: nothing is asked, made or sent
    if contacts_url.is_none_or(|url| url.trim().is_empty()) {
        return Ok(Enabled::Unavailable);
    }
    let account = &asked.account;
    if !phone.ask() {
        return Ok(Enabled::PermissionDenied);
    }
    let kept = Credentials::load(keys, &account.id);
    let replace = kept.as_ref().map(|kept| kept.app_password_id.as_str()).unwrap_or("");
    let form: Vec<(&str, &str)> = if replace.is_empty() {
        Vec::new()
    } else {
        vec![("replaceAppPasswordId", replace)]
    };
    let (status, answer) = poster.post(account, &asked.key, PASSWORD_PATH, &form)?;
    if status >= 400 {
        return Err(format!("the server answered {status}"));
    }
    match answer["reasonCode"].as_str().unwrap_or("") {
        "reauthRequired" => return Ok(Enabled::ReauthRequired),
        "unavailable" => return Ok(Enabled::Unavailable),
        "refused" => {
            let reason = answer["reason"].as_str().unwrap_or("").trim().to_string();
            return Ok(Enabled::Refused(reason));
        }
        _ => {}
    }
    let credentials = credentials_of(&answer).ok_or("the server's answer has no password")?;
    credentials.save(keys, &account.id).map_err(|err| err.to_string())?;
    if !phone.add_account(&account.id, &account_name(&account.username, &account.server), period) {
        forget_credentials(keys, &account.id);
        revoke(asked, &credentials, poster);
        return Err("Android did not take the contacts account".to_string());
    }
    log::info!("Contacts: the sync is on for {}", account.id);
    Ok(Enabled::On)
}

/// Turn the sync off for `account`: its password revoked on the server (when `asked`, the account with its key, is
/// there to ask; a failure is logged and the rest goes on), the key store's entry deleted, the Android account removed.
pub(crate) fn disable(keys: &Keys, account: &str, asked: Option<&Asked>, phone: &dyn Phone, poster: &dyn Poster) {
    if let (Some(kept), Some(asked)) = (Credentials::load(keys, account), asked) {
        revoke(asked, &kept, poster);
    }
    forget(keys, account, phone);
}

/// `account` signed out, or its sync turned off: the key store's entry deleted and the Android account removed, with
/// no request.
pub(crate) fn forget(keys: &Keys, account: &str, phone: &dyn Phone) {
    forget_credentials(keys, account);
    phone.remove_account(account);
}

fn forget_credentials(keys: &Keys, account: &str) {
    if let Err(err) = Credentials::forget(keys, account) {
        log::warn!("Contacts: the sync's credentials of {account} were not deleted: {err}");
    }
}

/// The password of `credentials` revoked on `asked`'s server; a failure is logged (the server lists it, and it ends
/// with the device key).
fn revoke(asked: &Asked, credentials: &Credentials, poster: &dyn Poster) {
    let form = [("appPasswordId", credentials.app_password_id.as_str())];
    match poster.post(&asked.account, &asked.key, REVOKE_PATH, &form) {
        Ok((status, _)) if status < 400 => {}
        Ok((status, _)) => log::warn!(
            "Contacts: the password of {} was not revoked: {status}",
            asked.account.id
        ),
        Err(err) => log::warn!("Contacts: the password of {} was not revoked: {err}", asked.account.id),
    }
}

/// The state for the shell's phone check: `available` (the server has contact books), `on` (the password kept and the
/// Android account there), and from the phone's last sync (`native`, `ContactsSync.state`) `lastSync` (Unix
/// milliseconds), `error` (`unauthorized`: the password is revoked or ended, turn the sync on again; `failed`;
/// `permission`), `message` (an error's detail) and `notSynced` (what is left for the next sync).
pub(crate) fn state_of(available: bool, kept: bool, native: &Value) -> Value {
    let on = kept && native["exists"].as_bool() == Some(true);
    let field = |name: &str| if on { native[name].clone() } else { Value::Null };
    json!({
        "available": available,
        "on": on,
        "lastSync": field("lastSync"),
        "error": field("error"),
        "message": field("message"),
        "notSynced": native["notSynced"].as_u64().filter(|_| on).unwrap_or(0),
    })
}

/// A sync's answer (`moqui_client::carddav::sync_account`'s JSON) with the periodic sync's interval (`period`, seconds),
/// which the sync adapter sets again when it changed (a push registration made or lost since).
pub(crate) fn with_period(answer: &str, push_registered: bool) -> String {
    let mut json: Value = serde_json::from_str(answer)
        .unwrap_or_else(|_| json!({"error": "failed", "message": "the sync's answer does not parse"}));
    if let Some(fields) = json.as_object_mut() {
        fields.insert("period".to_string(), period(push_registered).into());
    }
    json.to_string()
}

/// One sync of `account`'s contacts, for the sync adapter (`Native.contactsSync`): its plan, or why not, as JSON, with
/// the periodic sync's interval. An account not signed in here has the sync off. Never on the main thread: it makes the
/// CardDAV requests.
pub(crate) fn sync(dir: &Path, account: &str, local_json: &str) -> String {
    if !crate::native::network_ready() {
        return json!({"error": "failed", "message": "no requests can be made (the TLS verifier did not start)"})
            .to_string();
    }
    let core = match crate::native::core_in(dir) {
        Ok(core) => core,
        Err(err) => return json!({"error": "failed", "message": err}).to_string(),
    };
    if !crate::native::signed_in_ids(&core).iter().any(|id| id == account) {
        return json!({"error": "off"}).to_string();
    }
    let answer = moqui_client::carddav::sync_account(core.keys(), account, local_json);
    with_period(&answer, crate::native::push_registered(dir, account))
}

/// The accounts offered the sync once after their sign-in, in `contacts.json` of the client's directory.
#[derive(Debug, Default, Clone, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
pub(crate) struct ContactsOffers {
    #[serde(default)]
    offered: BTreeSet<String>,
}

impl ContactsOffers {
    fn file(dir: &Path) -> PathBuf {
        dir.join("contacts.json")
    }

    /// The offers of `dir`, or none.
    pub(crate) fn load(dir: &Path) -> Self {
        std::fs::read(Self::file(dir))
            .ok()
            .and_then(|bytes| serde_json::from_slice(&bytes).ok())
            .unwrap_or_default()
    }

    /// Keep them.
    pub(crate) fn save(&self, dir: &Path) -> Result<(), String> {
        let bytes = serde_json::to_vec(self).map_err(|err| err.to_string())?;
        std::fs::create_dir_all(dir).map_err(|err| format!("{}: {err}", dir.display()))?;
        let path = Self::file(dir);
        let temp = path.with_extension("json.part");
        std::fs::write(&temp, bytes).map_err(|err| format!("{}: {err}", temp.display()))?;
        std::fs::rename(&temp, &path).map_err(|err| format!("{}: {err}", path.display()))
    }

    /// Whether `account` is offered the sync now: not offered since its sign-in. Taken: the next ask is not.
    pub(crate) fn take(&mut self, account: &str) -> bool {
        self.offered.insert(account.to_string())
    }

    /// `account` signed out: its next sign-in is offered the sync again. Whether that changed anything.
    pub(crate) fn forget(&mut self, account: &str) -> bool {
        self.offered.remove(account)
    }
}

/// Whether the shell offers the sync to `account` now ([`ContactsOffers::take`], only where its server has contact
/// books and the sync is off).
pub(crate) fn offer(dir: &Path, account: &str, state: &Value) -> bool {
    if state["available"].as_bool() != Some(true) || state["on"].as_bool() == Some(true) {
        return false;
    }
    let mut offers = ContactsOffers::load(dir);
    if !offers.take(account) {
        return false;
    }
    if let Err(err) = offers.save(dir) {
        log::warn!("Contacts: the offer was not noted: {err}");
    }
    true
}

/// `account` signed out: the next sign-in is offered the sync again.
pub(crate) fn forget_offer(dir: &Path, account: &str) {
    let mut offers = ContactsOffers::load(dir);
    if offers.forget(account) {
        if let Err(err) = offers.save(dir) {
            log::warn!("Contacts: the offer of a signed-out account was not forgotten: {err}");
        }
    }
}

/// Android's side of the sync (`ContactsSync`, through JNI); nothing off Android.
pub(crate) struct AndroidPhone;

impl Phone for AndroidPhone {
    fn ask(&self) -> bool {
        #[cfg(target_os = "android")]
        return crate::android::contacts_sync_ask().unwrap_or_else(|err| {
            log::warn!("Contacts: the permissions were not asked: {err}");
            false
        });
        #[cfg(not(target_os = "android"))]
        false
    }

    fn add_account(&self, account: &str, name: &str, period: u32) -> bool {
        #[cfg(target_os = "android")]
        return crate::android::contacts_add_account(account, name, period).unwrap_or_else(|err| {
            log::warn!("Contacts: the account was not made: {err}");
            false
        });
        #[cfg(not(target_os = "android"))]
        {
            log::info!("No phone account here for {account} ({name}, every {period} s)");
            false
        }
    }

    fn remove_account(&self, account: &str) {
        #[cfg(target_os = "android")]
        if let Err(err) = crate::android::contacts_remove_account(account) {
            log::warn!("Contacts: the account of {account} was not removed: {err}");
        }
        #[cfg(not(target_os = "android"))]
        log::info!("No phone account here to remove for {account}");
    }
}

/// The phone's side of the state (`ContactsSync.state`: `{exists, lastSync, error, message}`); none off Android.
pub(crate) fn native_state(account: &str) -> Value {
    #[cfg(target_os = "android")]
    {
        match crate::android::contacts_state(account) {
            Ok(text) => serde_json::from_str(&text).unwrap_or(Value::Null),
            Err(err) => {
                log::warn!("Contacts: the phone's sync state was not read: {err}");
                Value::Null
            }
        }
    }
    #[cfg(not(target_os = "android"))]
    {
        let _ = account;
        Value::Null
    }
}

#[cfg(target_os = "android")]
mod entries {
    //! `org.moqui.mobile.Native.contactsSync`, called on the sync adapter's thread (never the main one).

    use std::path::PathBuf;

    use jni::errors::LogErrorAndDefault;
    use jni::objects::{JClass, JString};
    use jni::EnvUnowned;

    /// `Native.contactsSync(dataDir, account, localJson)`: the sync's plan or why not, as JSON ([`super::sync`]).
    #[no_mangle]
    pub extern "system" fn Java_org_moqui_mobile_Native_contactsSync<'caller>(
        mut env: EnvUnowned<'caller>,
        _class: JClass<'caller>,
        data_dir: JString<'caller>,
        account: JString<'caller>,
        local: JString<'caller>,
    ) -> JString<'caller> {
        env.with_env(|env| -> Result<JString<'caller>, jni::errors::Error> {
            let dir = PathBuf::from(data_dir.try_to_string(env)?).join("client");
            let account = account.try_to_string(env)?;
            let local = local.try_to_string(env)?;
            env.new_string(super::sync(&dir, &account, &local))
        })
        .resolve::<LogErrorAndDefault>()
    }
}

#[cfg(test)]
#[path = "contacts_tests.rs"]
mod tests;
