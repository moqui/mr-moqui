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

//! The Android autofill service's native half (plans/Autofill-Tools.md §3.12, AT7): the Kotlin `MoquiAutofillService`
//! hands each request here as JSON (the app's package, the SHA-256 of its signing certificates the package manager
//! reports, the web domain a browser names), and the rules of `moqui_vault::fill` decide what may be filled, through the
//! current account's host vault session (`moqui_client::vault::host`, the same as the desktop's tools). The session
//! opens from device memory, whose key opens with a biometric or the lock screen (the unlock activity's
//! `BiometricPrompt`, `KeyVault`); it locks as every vault session of the app does.
//!
//! What goes back to Kotlin: the matches with no secret (name, username, the URI that matched), and the username and
//! password of the one the person picked, checked again, its use recorded for a vault others hold. A site is taken
//! only from a known browser ([`moqui_vault::fill::app::trusted_web_domain`]); an app is matched by its package and
//! signature, and added to an item at its first fill there, on the person's act.

// The service is Android's; its rules are tested on the desktop.
#![cfg_attr(not(target_os = "android"), allow(dead_code))]

use moqui_client::app::Client;
use moqui_client::vault::host::{HttpVaultRest, RestMemory, VaultRest, HOST_PAGE};
use moqui_client::vault::Restore;
use serde_json::{json, Value};
use zeroize::Zeroizing;

/// The most certificates a request names (an app signed with rotation history has a few).
const CERTIFICATES_MAX: usize = 8;

/// An autofill request, as the service reads it from the OS.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct Request {
    pub(crate) package: String,
    pub(crate) certificates: Vec<String>,
    pub(crate) web_domain: Option<String>,
    pub(crate) web_scheme: Option<String>,
}

impl Request {
    /// The request of the service's JSON `{package, certificates: [hex], webDomain, webScheme}`. `None` for one with no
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
            web_domain: text("webDomain"),
            web_scheme: text("webScheme").filter(|scheme| scheme == "http" || scheme == "https"),
        })
    }

    /// The site the request is for, when a known browser names it.
    pub(crate) fn site(&self) -> Option<String> {
        moqui_vault::fill::app::trusted_web_domain(&self.package, &self.certificates, self.web_domain.as_deref())
    }
}

/// The current account, its id and its server's vault REST with its key.
fn session(core: &Client) -> Result<(String, HttpVaultRest), String> {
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
/// device memory asks for.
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
        Ok(status) => status,
        Err(err) => json!({ "open": false, "error": err }),
    }
}

/// The matches of a request: locked, or each item with its name, username and the URI that matched; the site a known
/// browser named, else none (the app itself was matched).
pub(crate) fn matches(core: &Client, request: &Request) -> Value {
    let Ok((account, _)) = session(core) else {
        return json!({ "signedIn": false, "items": [] });
    };
    let vaults = core.vault();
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
    json!({ "signedIn": true, "locked": false, "items": items, "site": request.site() })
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
/// certificate, as `androidapp://<package>#sha256=<fingerprint>`. Never for a browser's site: a site is added in the
/// vault or by the desktop's "Add this site".
pub(crate) fn add_app(core: &Client, request: &Request, vault_id: &str, item_id: &str) -> Result<Value, String> {
    if request.site().is_some() {
        return Err("A browser's site is added to an item in the vault".to_string());
    }
    let (account, rest) = session(core)?;
    let certificate = request.certificates.first().ok_or("The app has no signature")?;
    let uri = moqui_vault::fill::app::app_uri(&request.package, certificate).ok_or("Not an app Android names")?;
    core.vault().host_add_uri(&account, &rest, vault_id, item_id, &uri)
}

#[cfg(test)]
#[path = "autofill_tests.rs"]
mod tests;
