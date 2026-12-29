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

//! Password sign-in for a device key: the REST `login` with `createLoginKey=true` and the device's name, as
//! `moqui tui --server` signs in, with the second factor's code when the account needs one. The password is posted
//! once and only the key is kept. Sign-out revokes the key on the server before the host forgets it.

use moqui_lib::error::Error;
use moqui_lib::remote_login::post_form;
pub use moqui_lib::remote_login::{CodeAsk, Sendable, SignIn};

use crate::http::{client, form_body};

/// Sign in to `base` as `username`, for a key named `device` (shown in the user's device list): the shared sign-in
/// (`moqui_lib::remote_login`) on this crate's client, so its TLS policy (the OS trust store).
///
/// # Errors
///
/// Returns the server's reason for a refused sign-in, a refusal for a sign-in with no key, or the transport's error
/// for a server that did not answer.
pub fn sign_in(base: &str, username: &str, password: &str, code: &str, device: &str) -> Result<SignIn, Error> {
    crate::local_network::person_connects(base)?;
    moqui_lib::remote_login::sign_in(&client()?, base, username, password, code, Some(device))
}

/// Have the server send a code to `factor`: `/rest/login` to pre-authenticate, then `sendOtp` in that session, with
/// its cookie and its CSRF token.
///
/// # Errors
///
/// Returns the server's reason, or the transport's.
pub fn send_code(base: &str, username: &str, password: &str, factor: &str) -> Result<(), Error> {
    moqui_lib::remote_login::send_code(&client()?, base, username, password, factor)
}

/// Revoke the device key on the server (`/rest/logout` with `revokeLoginKey=true`). The host forgets the key whether
/// or not this succeeds; a server that cannot be reached keeps the key until it expires or the user revokes it from
/// another device.
///
/// # Errors
///
/// Returns the transport's error, or the status of a refused logout.
pub fn sign_out(base: &str, key: &str) -> Result<(), Error> {
    let url = format!("{base}/rest/logout");
    let response = client()?
        .post(&url)
        .header("login_key", key)
        .header("Content-Type", "application/x-www-form-urlencoded")
        .body(form_body(&[("revokeLoginKey", "true")]))
        .send()
        .map_err(|err| Error::new(format!("{url}: {}", crate::http::transport(err))))?;
    let status = response.status().as_u16();
    if status >= 400 && status != 401 {
        return Err(Error::new(format!("{url}: HTTP {status}")));
    }
    Ok(())
}

/// How often a key waiting to be revoked is tried again, in millis.
const REVOKE_RETRY_MILLIS: i64 = 5 * 60 * 1000;

/// Revoke on their servers the device keys whose sign-out did not reach them ([`crate::keys::Keys::pending_revokes`]),
/// with `revoke` (`sign_out` but in a test): each the server answers (revoked, or no longer a key) goes from the list,
/// as does one past its life ([`crate::keys::PENDING_MILLIS`]); the rest wait, tried again at most every five minutes,
/// so a sign-out with the server unreachable does not leave the key good there for months (plans/archive/Security-Review.md
/// SEC-CLI-108). How many were revoked.
pub fn revoke_pending(keys: &crate::keys::Keys, now: i64, revoke: &dyn Fn(&str, &str) -> Result<(), Error>) -> usize {
    let pending = keys.pending_revokes();
    if pending.is_empty() {
        return 0;
    }
    let mut revoked = 0;
    let mut gone = Vec::new();
    let mut tried = Vec::new();
    for entry in pending {
        if now - entry.at > crate::keys::PENDING_MILLIS {
            gone.push(entry.key);
            continue;
        }
        // the first try at once, then at most every five minutes
        if entry.tried != entry.at && now - entry.tried < REVOKE_RETRY_MILLIS {
            continue;
        }
        match revoke(&entry.server, &entry.key) {
            Ok(()) => {
                revoked += 1;
                gone.push(entry.key);
            }
            Err(err) => {
                tracing::info!(
                    "A signed-out device key of {} is still to revoke there: {err}",
                    entry.server
                );
                tried.push(entry.key);
            }
        }
    }
    if !gone.is_empty() || !tried.is_empty() {
        // the list as it is now: a key that came while the servers were asked stays in it
        let kept = keys.change_pending_revokes(|pending| {
            pending.retain(|entry| !gone.contains(&entry.key));
            for entry in pending.iter_mut().filter(|entry| tried.contains(&entry.key)) {
                entry.tried = now;
            }
        });
        if let Err(err) = kept {
            tracing::warn!("The keys waiting to be revoked were not kept: {err}");
        }
    }
    revoked
}

/// The server's client config for the user the key signs in (`/qapps/clientConfig`): the user, the server's name and
/// the shell's settings. `Ok(None)` when the key is no longer valid (401).
///
/// # Errors
///
/// Returns the transport's error, or the status of another refusal.
pub fn client_config(base: &str, key: &str) -> Result<Option<serde_json::Value>, Error> {
    let url = format!("{base}/qapps/clientConfig");
    let response = client()?
        .get(&url)
        .header("Accept", "application/json")
        .header("login_key", key)
        .send()
        .map_err(|err| Error::new(format!("{url}: {}", crate::http::transport(err))))?;
    let status = response.status().as_u16();
    if status == 401 {
        return Ok(None);
    }
    if let Some(oldest) = crate::outdated::by_refusal(&response) {
        return Err(Error::new(crate::outdated::message(&oldest)));
    }
    let text = response.text().unwrap_or_default();
    if status >= 400 {
        return Err(Error::new(format!("{url}: HTTP {status}")));
    }
    serde_json::from_str(&text)
        .map(Some)
        .map_err(|err| Error::new(format!("{url}: {err}")))
}

/// [`client_config`] of a sign-in's new `key`, which the sign-in ends without when it cannot be used: a server that takes
/// no app of this version ([`crate::outdated::by_config`]) has the key revoked, and the person is told to update.
///
/// # Errors
///
/// Returns what [`client_config`] does, a refusal of the new key, or the message to update.
pub fn new_key_config(base: &str, key: &str) -> Result<serde_json::Value, Error> {
    let config = client_config(base, key)?.ok_or_else(|| Error::new("The server did not take the new key"))?;
    if let Some(oldest) = crate::outdated::by_config(&config) {
        if let Err(err) = sign_out(base, key) {
            tracing::info!("The key of a sign-in this app is too old for was not revoked: {err}");
        }
        return Err(Error::new(crate::outdated::message(&oldest)));
    }
    Ok(config)
}

/// The newest `server.clientApi` of `/qapps/clientConfig` this client knows: 1 the first, 2 added `renewClientDevice`,
/// 3 the compose `clientRef` (Compose's `saveDraft`, `upload` and `send` retried safely from a queue), 4 MD5's sync
/// contracts (the chat and mail changes feeds, `clientRef` on more mutations, conflicts and chunked uploads).
/// A server that sends a newer one may expect what this client does not do, so the shell asks for an update.
pub const CLIENT_API: u64 = 4;

/// The `clientApi` from which the client syncs on the server's changes feeds, sends its new outbox kinds, `seen`,
/// `baseStamp` and chunked uploads (MD5); below it, MD4's behavior.
pub const SYNC_API: u64 = 4;

/// What an account's server supports of the client's sync, from its client config: its `clientApi` and the
/// `server.features` its app adds (an inbox source's `features` operation, merged by `/qapps/clientConfig`).
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct ServerSync {
    /// The server's `clientApi`; 0 when its client config is not known.
    pub client_api: u64,
    /// `server.features.internalSendRef`: an internal message's send is made once by its `clientRef`, so it may be queued.
    pub internal_send_ref: bool,
    /// `server.features.mailChangesUncovered`: the Inbox stores (`internal`) the mail change cursor does not cover.
    pub mail_uncovered: Vec<String>,
    /// `server.features.placeRef`: Maps' `savePlace` keeps a place once by its `clientRef`, so a place saved offline
    /// may be queued (`map-place`, plans/archive/Maps-Offline.md §2.5).
    pub place_ref: bool,
    /// The server saves named window layouts idempotently by clientRef.
    pub window_layouts: bool,
    /// `server.features.webHosts`: the hosts a server page may ask the app to reach (the mobile app's
    /// `moquiDesktop.webRequest`), from the server's `client-pages@web-hosts`; none allows nothing.
    pub web_hosts: Vec<String>,
    /// `server.features.mediaHosts`: the hosts of the media a server page plays through the app's media relay
    /// (`moquiDesktop.mediaRelay`), from `client-pages@media-hosts`.
    pub media_hosts: Vec<String>,
    /// `server.features.contacts.addressBooksUrl`: the user's CardDAV address-book home, which the phone's contacts sync
    /// reads ([`crate::carddav`], plans/archive/Comms-Messaging2.md §4); none on a server without contact books (no mr-mantle),
    /// where the app does not offer the sync.
    pub contacts_url: Option<String>,
    /// `server.features.simSync`: the server keeps the phone's SIM threads as rooms (`chat@sim-sync`,
    /// plans/archive/Comms-Messaging2.md §2), so the phone APK's `sim-in` and `sim-sent` may be queued.
    pub sim_sync: bool,
    /// `server.oldestClient` when this app is older than it ([`crate::outdated`]): the app says to update and sends and
    /// reads nothing by itself.
    pub outdated: Option<String>,
}

impl ServerSync {
    /// What a client config's JSON says.
    #[must_use]
    pub fn of(config: &serde_json::Value) -> Self {
        let features = &config["server"]["features"];
        Self {
            client_api: server_client_api(config),
            internal_send_ref: features["internalSendRef"].as_bool() == Some(true),
            place_ref: features["placeRef"].as_bool() == Some(true),
            window_layouts: features["windowLayouts"].as_bool() == Some(true),
            mail_uncovered: strings(&features["mailChangesUncovered"]),
            web_hosts: strings(&features["webHosts"]),
            media_hosts: strings(&features["mediaHosts"]),
            contacts_url: features["contacts"]["addressBooksUrl"]
                .as_str()
                .map(str::trim)
                .filter(|url| !url.is_empty())
                .map(str::to_string),
            sim_sync: features["simSync"].as_bool() == Some(true),
            outdated: crate::outdated::by_config(config),
        }
    }

    /// Whether the server has MD5's sync contracts.
    #[must_use]
    pub fn syncs(&self) -> bool {
        self.client_api >= SYNC_API
    }

    /// Whether an internal message may be queued (`internal-send`).
    #[must_use]
    pub fn internal_send(&self) -> bool {
        self.syncs() && self.internal_send_ref
    }

    /// Whether a place saved offline may be queued (`map-place`).
    #[must_use]
    pub fn place_queue(&self) -> bool {
        self.syncs() && self.place_ref
    }

    /// Whether the phone's SIM texts and a send's answers may be queued (`sim-in`, `sim-sent`).
    #[must_use]
    pub fn sim_queue(&self) -> bool {
        self.syncs() && self.sim_sync
    }
}

/// The strings of a JSON list; none for anything else.
fn strings(list: &serde_json::Value) -> Vec<String> {
    list.as_array()
        .into_iter()
        .flatten()
        .filter_map(serde_json::Value::as_str)
        .map(str::to_string)
        .collect()
}

/// The server's `clientApi` in its client config, 1 when it sends none.
#[must_use]
pub fn server_client_api(config: &serde_json::Value) -> u64 {
    config
        .pointer("/server/clientApi")
        .and_then(serde_json::Value::as_u64)
        .unwrap_or(1)
}

/// The lifetime of this device's key, from the user's device list (`/qapps/clientDevices`, the row marked
/// `current`): its `fromDate` and `thruDate` in milliseconds. `Ok(None)` when the key is no longer valid (401) or
/// the list has no such row.
///
/// # Errors
///
/// Returns the transport's error, or the status of another refusal.
pub fn key_period(base: &str, key: &str) -> Result<Option<(i64, i64)>, Error> {
    let url = format!("{base}/qapps/clientDevices");
    let response = client()?
        .get(&url)
        .header("Accept", "application/json")
        .header("login_key", key)
        .send()
        .map_err(|err| Error::new(format!("{url}: {}", crate::http::transport(err))))?;
    let status = response.status().as_u16();
    if status == 401 {
        return Ok(None);
    }
    if status >= 400 {
        return Err(Error::new(format!("{url}: HTTP {status}")));
    }
    let value: serde_json::Value = serde_json::from_str(&response.text().unwrap_or_default())
        .map_err(|err| Error::new(format!("{url}: {err}")))?;
    Ok(current_period(&value))
}

/// The `current` row's `fromDate` and `thruDate` in a `clientDevices` answer.
fn current_period(value: &serde_json::Value) -> Option<(i64, i64)> {
    let row = value
        .get("deviceList")?
        .as_array()?
        .iter()
        .find(|row| row.get("current").and_then(serde_json::Value::as_bool) == Some(true))?;
    let millis = |name: &str| match row.get(name)? {
        serde_json::Value::Number(number) => number.as_i64(),
        serde_json::Value::String(text) => text.parse().ok(),
        _ => None,
    };
    Some((millis("fromDate")?, millis("thruDate")?))
}

/// Whether a key good from `from` to `thru` is renewed at `now`: when less than a third of its life is left.
#[must_use]
pub fn renew_due(from: i64, thru: i64, now: i64) -> bool {
    thru.saturating_sub(now) < thru.saturating_sub(from) / 3
}

/// A new key for this device (`/qapps/renewClientDevice`), with the same name and a full lifetime; the old key ends
/// a few minutes later. `Ok(None)` when the key is no longer valid (401).
///
/// # Errors
///
/// Returns the transport's error, or the reason of a refusal (a server older than `clientApi` 2 has no such page).
pub fn renew(base: &str, key: &str) -> Result<Option<String>, Error> {
    let url = format!("{base}/qapps/renewClientDevice");
    let (status, value) = post_form(&client()?, &url, &[], &[("login_key", key)])?;
    if status == 401 {
        return Ok(None);
    }
    match value.get("loginKey").and_then(serde_json::Value::as_str) {
        Some(renewed) if status < 400 && !renewed.is_empty() => Ok(Some(renewed.to_string())),
        _ => Err(Error::new(format!("{url}: HTTP {status}"))),
    }
}

#[cfg(test)]
#[path = "login_tests.rs"]
mod tests;
