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

//! The Android autofill service's native half (plans/archive/Autofill-Tools.md §3.12, AT7): the Kotlin `MoquiAutofillService`
//! hands each request here as JSON (the app's package, the SHA-256 of its signing certificates the package manager
//! reports, the web domain a browser names), and the rules of `moqui_vault::fill` decide what may be filled, through the
//! current account's host vault session (`moqui_client::vault::host`, the same as the desktop's tools). The session
//! opens from device memory, whose key opens with a biometric or the lock screen (the unlock activity's
//! `BiometricPrompt`, `KeyVault`); it locks as every vault session of the app does.
//!
//! What goes back to Kotlin: the matches with no secret (name, username, the URI that matched), and the username and
//! password of the one the person picked, checked again, its use recorded for a vault others hold. A site is taken
//! only from a known browser ([`moqui_vault::fill::app::trusted_web_domain`]); an app is matched by its package and
//! signature, and added to an item at its first fill there, on the person's act. A sign-in the OS asks to save (its
//! save request) is saved on the person's pick, as a new item or a matching item's new password ([`save`]).

// The service is Android's; its rules are tested on the desktop.
#![cfg_attr(not(target_os = "android"), allow(dead_code))]

use moqui_client::app::Client;
use moqui_client::vault::host::{HttpVaultRest, RestMemory, VaultRest, HOST_PAGE};
use moqui_client::vault::Restore;
use serde_json::{json, Value};
use zeroize::Zeroizing;

/// How old the host session's list of the open vaults may be when a fill or the provider asks for matches: past it the
/// list is read again, so an item or a passkey made on another device or page since is offered.
pub(crate) const REFRESH_AFTER_MS: i64 = 30_000;

/// The most certificates a request names (an app signed with rotation history has a few).
const CERTIFICATES_MAX: usize = 8;

/// An autofill request, as the service reads it from the OS.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct Request {
    pub(crate) package: String,
    /// The app's signing certificates, its current signer first (`AutofillFields.certificates`: a rotated app's
    /// history newest first), so an app added to an item or saved is pinned to its current key, never a retired one;
    /// a match takes any of them (`fill::app::app_matches`).
    pub(crate) certificates: Vec<String>,
    pub(crate) web_domain: Option<String>,
    pub(crate) web_scheme: Option<String>,
    /// The form is a web page's, whatever shows it: a browser, or an app's own web view.
    pub(crate) web: bool,
}

impl Request {
    /// The request of the service's JSON `{package, certificates: [hex], webDomain, webScheme, web}`. `None` for one with no
    /// package that Android allows, or no certificate.
    pub(crate) fn of(json: &Value) -> Option<Request> {
        let package = json["package"].as_str()?.trim().to_string();
        if !moqui_vault::fill::app::valid_package(&package) {
            return None;
        }
        let certificates: Vec<String> = json["certificates"]
            .as_array()?
            .iter()
            .filter_map(|cert| cert.as_str().and_then(moqui_vault::fill::app::fingerprint))
            .take(CERTIFICATES_MAX)
            .collect();
        if certificates.is_empty() {
            return None;
        }
        let text = |name: &str| {
            json[name]
                .as_str()
                .map(str::trim)
                .filter(|value| !value.is_empty() && value.len() <= 253)
                .map(str::to_string)
        };
        Some(Request {
            package,
            certificates,
            web: json["web"] == json!(true)
                || json["webDomain"]
                    .as_str()
                    .is_some_and(|domain| !domain.trim().is_empty()),
            web_domain: text("webDomain"),
            web_scheme: text("webScheme").filter(|scheme| scheme == "http" || scheme == "https"),
        })
    }

    /// What a known browser that names its site says of the page's connection; `None` for an app.
    pub(crate) fn connection(&self) -> Option<&'static str> {
        self.site()
            .map(|_| moqui_vault::fill::app::Connection::of(self.web_scheme.as_deref()).as_str())
    }

    /// Why the app itself may not stand for the form's site, for the person: a known browser by its signature that names
    /// no site, or a page shown by an app that is no known browser, which may be a browser and show any site. `None`
    /// for an app's own form.
    pub(crate) fn not_the_apps(&self) -> Option<&'static str> {
        if moqui_vault::fill::app::trusted_web_domain(&self.package, &self.certificates, Some("site")).is_some() {
            return Some("The browser did not name the site.");
        }
        self.web.then_some(
            "This form is a web page in an app that MR Moqui does not know as a browser, so it cannot tell whose site it is.",
        )
    }

    /// [`Self::not_the_apps`] with what to do about it, where the app would be added to a sign-in.
    pub(crate) fn not_added(&self) -> Option<String> {
        self.not_the_apps()
            .map(|why| format!("{why} Copy the sign-in from your vault instead."))
    }

    /// The site the request is for, when a known browser names it.
    pub(crate) fn site(&self) -> Option<String> {
        moqui_vault::fill::app::trusted_web_domain(&self.package, &self.certificates, self.web_domain.as_deref())
    }
}

/// The current account, its id and its server's vault REST with its key.
pub(crate) fn session(core: &Client) -> Result<(String, HttpVaultRest), String> {
    let (account, key) = core.current().ok_or("Sign in to a server in the app first")?;
    let key = key.ok_or("This account has no key on this phone: sign in again")?;
    let rest = HttpVaultRest {
        server: account.server.clone(),
        key: Zeroizing::new(key),
    };
    Ok((account.id, rest))
}

/// Open the account's host session from device memory (the unlock activity, after the person's biometric or lock
/// screen opened the memory's key), and read the vaults. The activity is the person's act, so it is the confirmation
/// device memory asks for. The status answered says `unlocked` when this call's restore opened the session (its
/// prompt verified the person now), and not when it was already open.
pub(crate) fn unlock(core: &Client) -> Value {
    let (account, rest) = match session(core) {
        Ok(found) => found,
        Err(err) => return json!({ "open": false, "error": err }),
    };
    let vaults = core.vault();
    if vaults.host_status(&account)["open"] == json!(true) {
        return vaults.host_status(&account);
    }
    let memory = RestMemory(&rest as &dyn VaultRest);
    let confirm = || Some(moqui_client::vault::now_ms());
    let restored = vaults.restore_at(
        &account,
        HOST_PAGE,
        true,
        &memory,
        moqui_client::vault::now_ms(),
        &confirm,
    );
    if !matches!(restored, Restore::Opened(_)) {
        return json!({ "open": false, "error": "Device memory did not open the vault: open it in the app once with \"Remember on this device\"" });
    }
    match vaults.host_load(&account, &rest) {
        Ok(mut status) => {
            status["unlocked"] = json!(true);
            status
        }
        Err(err) => json!({ "open": false, "error": err }),
    }
}

/// How long a query waits for a refresh of the open vaults before it answers from what is held (the refresh goes on,
/// for the next query): a slow server neither holds the native code's one thread (calls, pushes) nor makes the OS give
/// up on the provider's query.
const REFRESH_WAIT: std::time::Duration = std::time::Duration::from_secs(2);

/// The refresh running in the process, by its start (epoch millis), 0 for none: one at a time, a query meanwhile
/// answers from what is held. One running past [`REFRESH_HUNG_MS`] (a server that never answers) lets a new one start.
static REFRESHING: std::sync::atomic::AtomicI64 = std::sync::atomic::AtomicI64::new(0);

/// How long a refresh may run before a new one may start beside it.
const REFRESH_HUNG_MS: i64 = 120_000;

/// The refresh's mark, cleared when it ends however it ends (a panic too), unless a newer refresh took it over.
struct Refreshing(i64);

impl Drop for Refreshing {
    fn drop(&mut self) {
        let _ = REFRESHING.compare_exchange(
            self.0,
            0,
            std::sync::atomic::Ordering::SeqCst,
            std::sync::atomic::Ordering::SeqCst,
        );
    }
}

/// The open vaults read again when the host session's list of them is older than [`REFRESH_AFTER_MS`], on a thread
/// of its own, waited for at most [`REFRESH_WAIT`]; a failure is logged and what was held is answered (a lock while
/// it read leaves the session locked, which the caller reads again).
pub(crate) fn refresh(core: &Client, account: &str, rest: HttpVaultRest) {
    let shared = crate::native::current_core().filter(|shared| std::ptr::eq(shared.as_ref(), core));
    let Some(shared) = shared else {
        refresh_now(core, account, &rest);
        return;
    };
    let now = moqui_client::vault::now_ms();
    let running = REFRESHING.load(std::sync::atomic::Ordering::SeqCst);
    if running != 0 && now - running < REFRESH_HUNG_MS {
        return;
    }
    if REFRESHING
        .compare_exchange(
            running,
            now,
            std::sync::atomic::Ordering::SeqCst,
            std::sync::atomic::Ordering::SeqCst,
        )
        .is_err()
    {
        return;
    }
    let mark = Refreshing(now);
    let (done, finished) = std::sync::mpsc::channel();
    let account = account.to_string();
    let started = std::thread::Builder::new()
        .name("vault-refresh".to_string())
        .spawn(move || {
            let _mark = mark;
            refresh_now(&shared, &account, &rest);
            let _ = done.send(());
        });
    match started {
        // a refused spawn drops the closure, and with it the mark
        Ok(_) => {
            let _ = finished.recv_timeout(REFRESH_WAIT);
        }
        Err(err) => log::warn!("Autofill: the open vaults' refresh did not start: {err}"),
    }
}

/// [`refresh`]'s work: the device key refused locks the account's sessions (`host_refresh`), and the account is
/// checked as the app checks a refused key (signed out), or at the app's next start in a process with no app screen.
fn refresh_now(core: &Client, account: &str, rest: &HttpVaultRest) {
    match core.vault().host_refresh(account, rest, REFRESH_AFTER_MS) {
        Ok(_) => {}
        Err(err) if err == moqui_client::vault::server::ServerError::Revoked.to_string() => {
            log::info!("Autofill: the server no longer takes this device's key; the vault is locked");
            match (crate::native::host(), core.current()) {
                (Some(host), Some((found, _))) if found.id == account => {
                    moqui_client::app::ClientHost::check_key(host.as_ref(), &found);
                }
                _ => log::info!("Autofill: the app checks the account's key when it starts"),
            }
        }
        Err(err) => log::info!("Autofill: the open vaults were not read again: {err}"),
    }
}

/// The matches of a request: locked, or each item with its name, username and the URI that matched; the site a known
/// browser named, else none (the app itself was matched).
pub(crate) fn matches(core: &Client, request: &Request) -> Value {
    let Ok((account, rest)) = session(core) else {
        return json!({ "signedIn": false, "items": [] });
    };
    let vaults = core.vault();
    if vaults.host_status(&account)["open"] != json!(true) {
        return json!({ "signedIn": true, "locked": true, "items": [], "site": request.site() });
    }
    refresh(core, &account, rest);
    // a lock while it read (or the device key refused) leaves it locked: the unlock is offered, not an empty list
    if vaults.host_status(&account)["open"] != json!(true) {
        return json!({ "signedIn": true, "locked": true, "items": [], "site": request.site() });
    }
    let items: Vec<Value> = vaults
        .host_app_matches(
            &account,
            &request.package,
            &request.certificates,
            request.web_domain.as_deref(),
            request.web_scheme.as_deref(),
        )
        .into_iter()
        .map(|(item, candidate)| {
            json!({ "vaultId": item.vault_id, "itemId": item.item_id, "name": item.name,
                    "username": item.shown["username"], "uri": candidate.uri, "hasCode": item.has_code,
                    "insecure": candidate.insecure })
        })
        .collect();
    let status = vaults.host_status(&account);
    json!({ "signedIn": true, "locked": false, "items": items, "site": request.site(), "connection": request.connection(),
            "notAdded": request.not_added(), "notTheApps": request.not_the_apps(), "vaults": open_vaults(&status), "leftOut": left_out(&status) })
}

/// What a host session's status says of items left out as older copies than this phone has seen, a line for each vault: an
/// item missing from the matches may be one. Null when none is.
pub(crate) fn left_out(status: &Value) -> Value {
    let lines: Vec<String> = status["vaults"]
        .as_array()
        .into_iter()
        .flatten()
        .filter_map(|vault| {
            let said = vault["leftOut"].as_str()?;
            Some(match vault["name"].as_str().filter(|name| !name.is_empty()) {
                Some(name) => format!("{name}: {said}"),
                None => said.to_string(),
            })
        })
        .collect();
    if lines.is_empty() {
        Value::Null
    } else {
        json!(lines.join("\n"))
    }
}

/// The open vaults of a host session's status, by id and name: where a new sign-in can be saved.
pub(crate) fn open_vaults(status: &Value) -> Vec<Value> {
    status["vaults"]
        .as_array()
        .map(|vaults| {
            vaults
                .iter()
                .filter(|vault| vault["open"] == json!(true))
                .map(|vault| json!({ "vaultId": vault["vaultId"], "name": vault["name"] }))
                .collect()
        })
        .unwrap_or_default()
}

/// The username and password of `item_id` for the request, checked again against it, the use recorded for a vault
/// others hold; with the one-time code when the item has a seed (for the clipboard, §3.12 "Codes").
pub(crate) fn values(core: &Client, request: &Request, vault_id: &str, item_id: &str) -> Result<Value, String> {
    let (account, rest) = session(core)?;
    let vaults = core.vault();
    let (item, candidate) = vaults
        .host_app_matches(
            &account,
            &request.package,
            &request.certificates,
            request.web_domain.as_deref(),
            request.web_scheme.as_deref(),
        )
        .into_iter()
        .find(|(item, _)| item.vault_id == vault_id && item.item_id == item_id)
        .ok_or("That sign-in is not for this app or site")?;
    let password = vaults.host_field(&account, vault_id, item_id, "password")?;
    let code = if item.has_code {
        vaults
            .host_code(&account, vault_id, item_id)
            .ok()
            .and_then(|code| code["code"].as_str().map(str::to_string))
    } else {
        None
    };
    if let Err(err) = vaults.host_record_use(&rest, &item, "VeItemFill", Some(&candidate.uri)) {
        log::warn!("Autofill: the fill was not recorded in the vault's events: {err}");
    }
    Ok(json!({ "username": item.shown["username"], "password": password.as_str(), "code": code }))
}

/// The items an app's request could be given once the person adds the app to one: the open vaults' sign-ins, by name.
pub(crate) fn others(core: &Client, text: &str) -> Value {
    let Ok((account, _)) = session(core) else {
        return json!({ "items": [] });
    };
    let items: Vec<Value> = core
        .vault()
        .host_search(&account, text)
        .into_iter()
        .filter(|item| item.item_type == "login" && !item.operational)
        .take(30)
        .map(|item| {
            json!({ "vaultId": item.vault_id, "itemId": item.item_id, "name": item.name,
                             "username": item.shown["username"] })
        })
        .collect();
    json!({ "items": items })
}

/// The app of a request added to an item (§3.12: at its first fill there, on the person's act): its package and first
/// certificate, as `androidapp://<package>#sha256=<fingerprint>`. Never for a browser's site (a site is added in the
/// vault or by the desktop's "Add this site"), nor for an app that shows a web page ([`Request::not_the_apps`]).
pub(crate) fn add_app(core: &Client, request: &Request, vault_id: &str, item_id: &str) -> Result<Value, String> {
    if request.site().is_some() {
        return Err("A browser's site is added to an item in the vault".to_string());
    }
    if let Some(why) = request.not_added() {
        return Err(why);
    }
    let (account, rest) = session(core)?;
    let certificate = request.certificates.first().ok_or("The app has no signature")?;
    let uri = moqui_vault::fill::app::app_uri(&request.package, certificate).ok_or("Not an app Android names")?;
    core.vault().host_add_uri(&account, &rest, vault_id, item_id, &uri)
}

/// The longest name and username a saved sign-in takes, in characters.
const SAVE_TEXT_MAX: usize = 300;
/// The longest password a saved sign-in takes, in characters.
const SAVE_PASSWORD_MAX: usize = 1000;

/// A sign-in the OS asked to save (`MoquiAutofillService.onSaveRequest`): the name the person gave it, and the username
/// and password the form held. The password is never logged and is cleared when this goes.
pub(crate) struct Save {
    pub(crate) name: String,
    pub(crate) username: String,
    pub(crate) password: Zeroizing<String>,
}

impl Save {
    /// A save of the name and username the person gave, clipped and of no control character, and the password whole
    /// (`Native.autofillSave` hands it apart from the rest, as UTF-8 bytes it clears), a tab or any other character
    /// kept. Refused, each with its reason: no password, one too long to be one, and one with a NUL (a cleared array is
    /// never saved over a real password) or U+FFFD (an encoding gone wrong).
    pub(crate) fn of(name: &str, username: &str, password: Zeroizing<String>) -> Result<Save, String> {
        if password.is_empty() {
            return Err("Nothing to save: the form had no password".to_string());
        }
        if password.chars().count() > SAVE_PASSWORD_MAX {
            return Err(format!(
                "The password is longer than {SAVE_PASSWORD_MAX} characters: it was not saved"
            ));
        }
        if password
            .chars()
            .any(|ch| ch == '\0' || ch == char::REPLACEMENT_CHARACTER)
        {
            return Err("The password did not read whole: submit the form again".to_string());
        }
        let text = |value: &str| -> String {
            value
                .chars()
                .filter(|ch| !ch.is_control())
                .take(SAVE_TEXT_MAX)
                .collect::<String>()
                .trim()
                .to_string()
        };
        Ok(Save {
            name: text(name),
            username: text(username),
            password,
        })
    }

    /// A password's UTF-8 bytes as a string, with no copy left behind: `None` (the bytes cleared) when they are not
    /// UTF-8.
    pub(crate) fn password_of(bytes: Vec<u8>) -> Option<Zeroizing<String>> {
        match String::from_utf8(bytes) {
            Ok(text) => Some(Zeroizing::new(text)),
            Err(err) => {
                let _ = Zeroizing::new(err.into_bytes());
                None
            }
        }
    }
}

/// The website or app a sign-in saved from a request is for: a known browser's site as `https://<site>` or
/// `http://<site>`, as the browser said; empty when it did not say which (the save screen tells the person, who adds the
/// address to the item once they checked it), or the app itself as `androidapp://<package>#sha256=<fingerprint>`. Refused
/// is a site that is not a host name, a known browser that names none, and a web page in another app
/// ([`Request::not_the_apps`]): the sign-in would be saved for the browser, and offered on every site in it.
pub(crate) fn save_uri(request: &Request) -> Result<String, String> {
    if let Some(site) = request.site() {
        let host_name = !site.starts_with(['.', '-'])
            && site
                .chars()
                .all(|ch| ch.is_ascii_alphanumeric() || ch == '.' || ch == '-');
        if !host_name {
            return Err("The browser named a site that is not a host name".to_string());
        }
        return Ok(match request.web_scheme.as_deref() {
            Some(scheme) => format!("{scheme}://{site}"),
            None => String::new(),
        });
    }
    if let Some(why) = request.not_the_apps() {
        return Err(format!("Not saved. {why} Add the sign-in in your vault instead."));
    }
    let certificate = request.certificates.first().ok_or("The app has no signature")?;
    moqui_vault::fill::app::app_uri(&request.package, certificate).ok_or_else(|| "Not an app Android names".to_string())
}

/// Save a sign-in from the OS's save request, on the person's pick (§3.12 "Saving"): with `item_id`, the new password
/// of that item, which must be one of the request's matches (checked again here); else a new sign-in in `vault_id`,
/// named as given (the site or the package when blank), its website the request's ([`save_uri`]). The host session is
/// the one the unlock opened.
pub(crate) fn save(
    core: &Client,
    request: &Request,
    vault_id: &str,
    item_id: &str,
    sign_in: &Save,
) -> Result<Value, String> {
    let (account, rest) = session(core)?;
    let vaults = core.vault();
    if vaults.host_status(&account)["open"] != json!(true) {
        return Err("The vault is locked".to_string());
    }
    if !item_id.is_empty() {
        vaults
            .host_app_matches(
                &account,
                &request.package,
                &request.certificates,
                request.web_domain.as_deref(),
                request.web_scheme.as_deref(),
            )
            .into_iter()
            .find(|(item, _)| item.vault_id == vault_id && item.item_id == item_id)
            .ok_or("That sign-in is not for this app or site")?;
        return vaults.host_set_password(&account, &rest, vault_id, item_id, &sign_in.password);
    }
    let origin = save_uri(request)?;
    let name = if sign_in.name.is_empty() {
        request.site().unwrap_or_else(|| request.package.clone())
    } else {
        sign_in.name.clone()
    };
    let login = moqui_client::vault::host::NewLogin {
        name,
        username: sign_in.username.clone(),
        password: sign_in.password.clone(),
        origin,
    };
    vaults.host_new_login(&account, &rest, vault_id, &login)
}

#[cfg(test)]
#[path = "autofill_tests.rs"]
mod tests;
