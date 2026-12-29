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

//! The shell's commands (`moquiDesktop` on the shell's origin, the apps' `bridge.js`): the accounts, sign-in with a
//! password (and a second factor's code) for a device key, sign-out that revokes it, switching and removing accounts,
//! and opening a server page. The password passes through once; only the key is kept, in the key store, and no command
//! answers it. Each refuses a page that is not the shell ([`crate::ShellHost::is_shell_page`]).
//!
//! The device mode (`moqui_client::modes`): the sign-in asks for it when the build's conf says `choose`, and it is kept
//! with the account when it is created here; sign-out and a revocation of a `shared` account delete its data and the
//! account, and removing an account always does.
//!
//! The network calls run on Tauri's blocking pool (`spawn_blocking`): reqwest's blocking client must not run on the
//! main thread or in an async task. The others are `async` commands too, off the main thread: they read the key store,
//! or open and close windows.

use std::sync::Arc;

use moqui_client::account::{account_id, base_url, Account};
use moqui_client::conf::DeviceMode;
use moqui_client::login::SignIn;
use moqui_client::modes;
use serde_json::{json, Value};
use tauri::{AppHandle, Webview};

use crate::{state, ClientState};

/// Run `work` off the main thread and the async runtime, on Tauri's blocking pool; a panic in it is an error, not the
/// app's end and not a command that never answers. For a command whose work makes a request with reqwest's blocking
/// client (which panics in a debug build and blocks a runtime worker in release when run on one) or waits for the
/// person's answer to a native dialog. The apps' own commands use it too.
pub async fn blocking<T: Send + 'static>(
    work: impl FnOnce() -> Result<T, String> + Send + 'static,
) -> Result<T, String> {
    let caught = move || {
        std::panic::catch_unwind(std::panic::AssertUnwindSafe(work))
            .unwrap_or_else(|_| Err("The request failed unexpectedly".to_string()))
    };
    tauri::async_runtime::spawn_blocking(caught)
        .await
        .map_err(|err| format!("The request did not finish: {err}"))?
}

/// The client's state, for a page that is the shell.
pub(crate) fn shell_state<'a>(
    app: &'a AppHandle,
    webview: &Webview,
    nonce: Option<&str>,
) -> Result<tauri::State<'a, ClientState>, String> {
    let state = state(app)?;
    if !state.shell.is_shell_page(webview, nonce) {
        return Err("Only the app's shell may do that".to_string());
    }
    Ok(state)
}

/// The client's state, for a page that is the shell, when the app can make requests.
fn online_state<'a>(
    app: &'a AppHandle,
    webview: &Webview,
    nonce: Option<&str>,
) -> Result<tauri::State<'a, ClientState>, String> {
    let state = shell_state(app, webview, nonce)?;
    if !state.shell.network_ready() {
        return Err("This app cannot make secure connections on this device".to_string());
    }
    Ok(state)
}

/// The accounts (each with its device mode), the current one, whether it is signed in, the key store (`os` or `file`),
/// whether the device has a secure lock screen (null where the app cannot tell), the newest `clientApi` this app knows
/// the build's device mode (`choose` has the sign-in ask) and its start screen (`startPath`, null for none and on a host
/// that ignores it: [`crate::ShellHost::opens_start_path`]), and the sign-in a page asked for (`signInAsked`:
/// [`crate::sign_in_ask`]). No key.
pub fn state_json(state: &ClientState) -> Value {
    // the accounts as they are now, read without holding them while the keys are looked up
    let (current, accounts) = {
        let accounts = moqui_lib::sync::lock(state.core.accounts());
        (
            accounts.current().map(|account| account.id.clone()),
            accounts.list().to_vec(),
        )
    };
    let list: Vec<Value> = accounts
        .iter()
        .map(|account| {
            json!({
                "id": account.id,
                "server": account.server,
                "username": account.username,
                "display": account.display,
                "serverName": account.server_name,
                "signedIn": state.core.keys().get(&account.id).is_some(),
                "deviceMode": account.device_mode.map(DeviceMode::as_str),
            })
        })
        .collect();
    let signed_in = current.as_ref().is_some_and(|id| state.core.keys().get(id).is_some());
    json!({
        "accounts": list,
        "current": current,
        "signedIn": signed_in,
        "keyStore": state.core.keys().kind,
        "deviceSecure": state.shell.device_secure(),
        "clientApi": moqui_client::login::CLIENT_API,
        "deviceMode": state.core.conf().device_mode.as_str(),
        "signInAsked": state.sign_in_asked(),
        "startPath": state.shell.opens_start_path().then(|| state.core.conf().start_path.clone()).flatten(),
    })
}

/// [`state_json`], as the shell loads, with what it is to do once: tell the current account's user something
/// (`notice`), and clear the browser storage of accounts whose data was deleted (`clearScopes`, their storage scopes).
#[tauri::command(async)]
pub fn client_state(app: AppHandle, webview: Webview, nonce: Option<String>) -> Result<Value, String> {
    let state = shell_state(&app, &webview, nonce.as_deref())?;
    let mut answer = state_json(&state);
    let notice = answer["current"]
        .as_str()
        .and_then(|id| moqui_lib::sync::lock(&state.notice).remove(id));
    if let Some(notice) = notice {
        answer["notice"] = Value::String(notice);
    }
    let cleared = std::mem::take(&mut moqui_lib::sync::lock(&state.cleared).shell);
    answer["clearScopes"] = json!(cleared);
    // the token of the host's load of the shell with a query, once: the shell takes the query only with it
    answer["loadToken"] = json!(moqui_lib::sync::lock(&state.load_token).take());
    Ok(answer)
}

/// The comms screen the host has for the shell to show (a link of the OS or a notification), taken once: the shell of a
/// signed-in account asks as it mounts and when the host pokes it.
#[tauri::command(async)]
pub fn client_take_open(app: AppHandle, webview: Webview, nonce: Option<String>) -> Result<Option<String>, String> {
    let state = shell_state(&app, &webview, nonce.as_deref())?;
    // the shell shows its account, so no sign-in a page asked for shows any more
    state.give_up_sign_in_ask();
    let open = moqui_lib::sync::lock(&state.open_pending).take();
    Ok(open)
}

/// Sign in to `server` as `username`, with `code` once the server asks for one: `{status: "code", text, sendable}`,
/// or `{status: "signed-in"}`, with the account current and the shell loading it. `device_mode` is the user's choice,
/// `personal` or `shared`, when the build's conf says `choose`.
#[tauri::command]
#[allow(clippy::too_many_arguments)]
pub async fn client_sign_in(
    app: AppHandle,
    webview: Webview,
    nonce: Option<String>,
    server: String,
    username: String,
    password: String,
    code: Option<String>,
    device_mode: Option<String>,
) -> Result<Value, String> {
    let (wanted, device) = {
        let state = online_state(&app, &webview, nonce.as_deref())?;
        let wanted = sign_in_mode(&state, device_mode.as_deref())?;
        (wanted, state.shell.device_name())
    };
    let base = base_url(&server).map_err(|err| err.to_string())?;
    let username = username.trim().to_string();
    if username.is_empty() || password.is_empty() {
        return Err("The username and password are needed".to_string());
    }
    let signed = {
        let base = base.clone();
        let username = username.clone();
        blocking(move || {
            let code = code.unwrap_or_default();
            let signed = moqui_client::login::sign_in(&base, &username, &password, code.trim(), &device)
                .map_err(|err| err.to_string())?;
            let SignIn::Key(key) = signed else {
                return Ok((signed, None));
            };
            // who the key signs in, and the server's name, from its client config
            let config = moqui_client::login::new_key_config(&base, &key).map_err(|err| err.to_string())?;
            Ok((SignIn::Key(key), Some(config)))
        })
        .await?
    };
    let (key, config) = match signed {
        (SignIn::Code(ask), _) => {
            let sendable: Vec<Value> = ask
                .sendable
                .iter()
                .map(|factor| json!({ "id": factor.id, "label": factor.label }))
                .collect();
            return Ok(json!({ "status": "code", "text": ask.text, "sendable": sendable }));
        }
        (SignIn::Key(key), Some(config)) => (key, config),
        (SignIn::Key(_), None) => return Err("The server did not answer who signed in".to_string()),
    };
    signed_in(&app, &base, &username, &key, &config, wanted)?;
    Ok(json!({ "status": "signed-in" }))
}

/// The device mode a sign-in (by password, or an SSO start) asks for, the build's conf and the user's `chosen`; refused
/// for a shared one where the host says the device has no secure lock screen (SEC-CLI-113, [`modes::lock_allows`]).
pub(crate) fn sign_in_mode(state: &ClientState, chosen: Option<&str>) -> Result<Option<DeviceMode>, String> {
    let wanted = modes::wanted(state.core.conf().device_mode, chosen)?;
    modes::lock_allows(wanted, state.shell.device_secure())?;
    Ok(wanted)
}

/// A sign-in done (by password, or by SSO): the account kept with its key and the device mode it runs as (`wanted`
/// for a new account; one already personal stays so, and the shell says why), made current, and the shell loading it.
fn signed_in(
    app: &AppHandle,
    base: &str,
    username: &str,
    key: &str,
    config: &Value,
    wanted: Option<DeviceMode>,
) -> Result<(), String> {
    let state = state(app)?;
    signed_in_in(&state, base, username, key, config, wanted)
}

/// [`signed_in`] on the client's state.
pub(crate) fn signed_in_in(
    state: &ClientState,
    base: &str,
    username: &str,
    key: &str,
    config: &Value,
    wanted: Option<DeviceMode>,
) -> Result<(), String> {
    let username = config["username"]
        .as_str()
        .filter(|name| !name.is_empty())
        .unwrap_or(username)
        .to_string();
    if username.is_empty() {
        return Err("The server did not say who signed in".to_string());
    }
    let account = Account {
        id: account_id(base, &username),
        server: base.to_string(),
        username,
        user_id: config["userId"].as_str().unwrap_or_default().to_string(),
        display: config["userFullName"].as_str().unwrap_or_default().to_string(),
        server_name: config["server"]["name"].as_str().unwrap_or_default().to_string(),
        device_mode: None,
        ..Default::default()
    };
    let id = account.id.clone();
    let replaced = state.core.keys().get(&id);
    let held = replaced.is_some();
    state.core.keys().set(&id, key).map_err(|err| err.to_string())?;
    if let Some(old) = replaced.filter(|old| old != key) {
        key_replaced(state, &account, &old);
    }
    // a link kept while signed out is for the account that was current then: its own sign-in shows it, another's
    // drops it
    let same = moqui_lib::sync::lock(state.core.accounts())
        .current()
        .is_some_and(|current| current.id == id);
    let kept_link = moqui_lib::sync::lock(&state.open_pending).take().filter(|_| same);
    // the page that asked for this sign-in comes back, for its own account alone
    let asked = state.end_sign_in_ask().filter(|asked| asked.account == id);
    let kept_link = kept_link.or_else(|| asked.and_then(|asked| asked.path));
    // The old account's pages and origin must be unavailable before this one is current. An account signed in again
    // while it is signed in keeps what its own pages stored, a text not sent yet among it.
    if !(same && held) {
        state.shell.clear_page_storage();
    }
    state.shell.close_remotes(None);
    let told = {
        let mut accounts = moqui_lib::sync::lock(state.core.accounts());
        let kept = accounts.get(&id).and_then(|kept| kept.device_mode);
        let (mode, told) = modes::resolved(kept, wanted);
        accounts.put(Account {
            device_mode: mode,
            ..account
        });
        accounts.set_current(&id);
        accounts.save().map_err(|err| err.to_string())?;
        told
    };
    if told {
        moqui_lib::sync::lock(&state.notice).insert(id.clone(), modes::KEPT_PERSONAL.to_string());
    }
    if let Ok(bytes) = serde_json::to_vec(config) {
        // the sign-in's answer came over the public name
        state.core.config_seen(&id, &bytes, false);
        let kept = state.core.with_store(&id, |store| {
            store.put_answer("/qapps/clientConfig", "", "application/json", &bytes)
        });
        if let Some(Err(err)) = kept {
            tracing::warn!("The client config of {id} was not kept: {err}");
        }
    }
    state.core.mirror().forget(&id);
    // what waited for this sign-in goes now
    moqui_client::sync::flush::release_held(&state.core, &id);
    // its mesh radio, closed while it was signed out (plans/archive/Chat-Mesh.md §4.7)
    moqui_client::mesh::apply(&state.core, &id);
    switched_keeping(state, kept_link);
    state.shell.account_signed_in(&id);
    Ok(())
}

/// `account` signed in again while it held `old`: the server knows the two keys as two devices, so the old one would stay
/// good there after a later sign-out. It is revoked at the outbox's next pass, which the sign-in wakes, and with it ends
/// there what was made for it; the mesh radio's command key, which the server then no longer takes, goes here.
fn key_replaced(state: &ClientState, account: &Account, old: &str) {
    let now = moqui_client::sync::outbox::now_ms();
    if let Err(err) = state.core.keys().add_pending_revoke(&account.server, old, now) {
        tracing::warn!("The replaced device key of {} is not kept to revoke: {err}", account.id);
    }
    moqui_client::mesh::key_replaced(&state.core, &account.id);
}

/// The identity providers of `server` the shell may offer: `[{id, description, icon}]`.
#[tauri::command]
pub async fn client_sso_providers(
    app: AppHandle,
    webview: Webview,
    nonce: Option<String>,
    server: String,
) -> Result<Value, String> {
    online_state(&app, &webview, nonce.as_deref())?;
    let base = base_url(&server).map_err(|err| err.to_string())?;
    let providers = blocking(move || moqui_client::sso::providers(&base).map_err(|err| err.to_string())).await?;
    Ok(Value::Array(
        providers
            .into_iter()
            .map(|provider| json!({ "id": provider.id, "description": provider.description, "icon": provider.icon }))
            .collect(),
    ))
}

/// Sign in to `server` through its provider `auth_flow_id` in the system browser: the server hands the browser back to
/// the app (its redirect URI, [`sso_returned`]), which then signs in as a password sign-in does, with the
/// `device_mode` chosen.
#[tauri::command(async)]
pub fn client_sso_start(
    app: AppHandle,
    webview: Webview,
    nonce: Option<String>,
    server: String,
    auth_flow_id: String,
    device_mode: Option<String>,
) -> Result<(), String> {
    let state = online_state(&app, &webview, nonce.as_deref())?;
    let wanted = sign_in_mode(&state, device_mode.as_deref())?;
    let base = base_url(&server).map_err(|err| err.to_string())?;
    let (pending, url) = moqui_client::sso::start(
        &base,
        auth_flow_id.trim(),
        state.shell.sso_redirect(),
        &state.shell.device_name(),
    )
    .map_err(|err| err.to_string())?;
    let url = tauri::Url::parse(&url).map_err(|err| err.to_string())?;
    *moqui_lib::sync::lock(&state.sso) = Some((pending, wanted));
    state.shell.sso_starting();
    state.shell.open_external(&url);
    Ok(())
}

/// Give up an SSO sign-in waiting for the browser: a hand-back of it is passed over.
#[tauri::command(async)]
pub fn client_sso_cancel(app: AppHandle, webview: Webview, nonce: Option<String>) -> Result<(), String> {
    let state = shell_state(&app, &webview, nonce.as_deref())?;
    *moqui_lib::sync::lock(&state.sso) = None;
    Ok(())
}

/// The server's hand-back of an SSO sign-in (`<redirect>?code=…&state=…`): the code of the sign-in this app started
/// taken for a device key, off the main thread. A link when no sign-in is waiting is passed over; one for an old
/// sign-in or of another state is refused, and the shell shows why on its sign-in.
pub fn sso_returned(app: &AppHandle, link: &tauri::Url) {
    let Ok(state) = state(app) else {
        return;
    };
    // the sign-in of this link's state, taken only then: a link of another state (any page can open one) changes
    // nothing here, the sign-in under way included
    let link_state = moqui_client::sso::link_state(link.as_str());
    let pending = {
        let mut slot = moqui_lib::sync::lock(&state.sso);
        if slot
            .as_ref()
            .is_some_and(|(pending, _)| link_state.as_deref() == Some(pending.state.as_str()))
        {
            slot.take()
        } else {
            None
        }
    };
    let Some((pending, wanted)) = pending else {
        tracing::warn!("An SSO sign-in came back that this app is not waiting for; it is passed over");
        return;
    };
    if pending.stale() {
        sign_in_failed(&state, "That sign-in took too long; sign in again.", &pending.server);
        return;
    }
    let code = match moqui_client::sso::callback(link.as_str(), &pending) {
        Ok(code) => code,
        Err(err) => {
            sign_in_failed(&state, &err.to_string(), &pending.server);
            return;
        }
    };
    let device = state.shell.device_name();
    let app = app.clone();
    tauri::async_runtime::spawn_blocking(move || {
        let done = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| {
            moqui_client::sso::exchange(&pending, &code, &device)
                .map_err(|err| err.to_string())
                .and_then(|key| {
                    let config =
                        moqui_client::login::new_key_config(&pending.server, &key).map_err(|err| err.to_string())?;
                    signed_in(&app, &pending.server, "", &key, &config, wanted)
                })
        }))
        .unwrap_or_else(|_| Err("The sign-in failed unexpectedly".to_string()));
        if let Err(err) = done {
            tracing::warn!("The SSO sign-in to {} did not finish: {err}", pending.server);
            if let Ok(state) = crate::state(&app) {
                sign_in_failed(&state, &err, &pending.server);
            }
        }
    });
}

/// The shell's sign-in to `server`, saying why a sign-in failed.
fn sign_in_failed(state: &ClientState, reason: &str, server: &str) {
    let mut url = tauri::Url::parse("http://query.invalid/").unwrap_or_else(|_| unreachable!("a fixed url parses"));
    url.query_pairs_mut()
        .append_pair("signIn", "1")
        .append_pair("failed", reason)
        .append_pair("server", server);
    state.load_shell(url.query());
}

/// Have the server send a second factor's code to `factor`.
#[tauri::command]
pub async fn client_send_code(
    app: AppHandle,
    webview: Webview,
    nonce: Option<String>,
    server: String,
    username: String,
    password: String,
    factor: String,
) -> Result<(), String> {
    online_state(&app, &webview, nonce.as_deref())?;
    let base = base_url(&server).map_err(|err| err.to_string())?;
    blocking(move || {
        moqui_client::login::send_code(&base, username.trim(), &password, &factor).map_err(|err| err.to_string())
    })
    .await
}

/// Revoke `key` of `account` on its server, when the app can reach it; the key goes here all the same. One the server
/// did not hear of (the app could not make requests, or the server did not answer) is kept, sealed as the keys are, and
/// revoked at the outbox's next pass that reaches the server (`moqui_client::login::revoke_pending`), else it would stay
/// good there for up to 90 days (plans/archive/Security-Review.md SEC-CLI-108).
async fn revoke(state: &ClientState, account: &Account, key: String) {
    let pending = |key: &str| {
        let now = moqui_client::sync::outbox::now_ms();
        if let Err(err) = state.core.keys().add_pending_revoke(&account.server, key, now) {
            tracing::warn!("The device key of {} is not kept to revoke later: {err}", account.id);
        }
    };
    if !state.shell.network_ready() {
        pending(&key);
        return;
    }
    let shell = Arc::clone(&state.shell);
    let leaving = account.clone();
    let sent = key.clone();
    // the vault's device memory goes, and its record on the server while the key is still taken there (V5)
    let forgotten = state.core.vault().signed_out(&account.id);
    let revoked = blocking(move || {
        if let Some(memory_id) = forgotten {
            let server = moqui_client::vault::server::RestMemoryServer {
                server: &leaving.server,
                key: &sent,
            };
            moqui_client::vault::forget_on(&server, &memory_id);
        }
        shell.account_signing_out(&leaving, &sent);
        moqui_client::login::sign_out(&leaving.server, &sent).map_err(|err| err.to_string())
    })
    .await;
    if let Err(err) = revoked {
        tracing::warn!(
            "The device key of {} was not revoked on the server, and is kept to revoke later: {err}",
            account.id
        );
        pending(&key);
    }
}

/// Sign the current account out: its key revoked on the server (when it answers) and forgotten here; the shell then
/// shows the sign-in. A personal account stays in the list with its data, to sign in to again, unless the user asks
/// for its data to go too (`forget`, plans/archive/Security-Review.md SEC-CLI-08); a shared one is removed with its data
/// ([`signed_out_in`]).
#[tauri::command]
pub async fn client_sign_out(
    app: AppHandle,
    webview: Webview,
    nonce: Option<String>,
    forget: Option<bool>,
) -> Result<(), String> {
    let state = shell_state(&app, &webview, nonce.as_deref())?;
    let Some((account, key)) = state.core.current() else {
        return Ok(());
    };
    state.end_sign_in_ask();
    if let Some(key) = key {
        revoke(&state, &account, key).await;
    }
    signed_out_in(&state, &account.id, forget == Some(true));
    Ok(())
}

/// Show another account: its server's shell, and none of the other's pages or sockets.
#[tauri::command(async)]
pub fn client_switch_account(
    app: AppHandle,
    webview: Webview,
    nonce: Option<String>,
    id: String,
) -> Result<(), String> {
    let state = shell_state(&app, &webview, nonce.as_deref())?;
    switch_account(&state, &id)
}

/// Make the account `id` the current one and load its shell (the shell's switch, or the host's: the mobile app's
/// answered call is its account's).
///
/// # Errors
///
/// Returns an error for an account not kept here, or a list that is not saved.
pub fn switch_account(state: &ClientState, id: &str) -> Result<(), String> {
    if moqui_lib::sync::lock(state.core.accounts()).get(id).is_none() {
        return Err("No such account".to_string());
    }
    // The old account's pages and origin must be unavailable before this one is current.
    state.shell.clear_page_storage();
    state.shell.close_remotes(None);
    {
        let mut accounts = moqui_lib::sync::lock(state.core.accounts());
        if !accounts.set_current(id) {
            return Err("No such account".to_string());
        }
        accounts.save().map_err(|err| err.to_string())?;
    }
    switched(state);
    Ok(())
}

/// The sign-in, for another account.
#[tauri::command(async)]
pub fn client_add_account(app: AppHandle, webview: Webview, nonce: Option<String>) -> Result<(), String> {
    let state = shell_state(&app, &webview, nonce.as_deref())?;
    state.end_sign_in_ask();
    state.load_shell(Some("signIn=1"));
    Ok(())
}

/// Remove an account from this device, whatever its device mode: its key revoked (when the server answers) and
/// forgotten, its store, its chat store keys and its entry deleted. Answers the accounts as `client_state` does.
#[tauri::command]
pub async fn client_remove_account(
    app: AppHandle,
    webview: Webview,
    nonce: Option<String>,
    id: String,
) -> Result<Value, String> {
    let state = shell_state(&app, &webview, nonce.as_deref())?;
    let Some((account, key)) = state.core.account(&id) else {
        return Ok(state_json(&state));
    };
    if let Some(key) = key {
        revoke(&state, &account, key).await;
    }
    if let Err(err) = state.core.keys().delete(&id) {
        tracing::error!("The key of {id} was not removed from the key store: {err}");
    }
    // its notifications and shortcuts go with it, as at a sign-out (SEC-CLI-100)
    state.shell.account_signed_out(&id);
    let was_current = moqui_lib::sync::lock(state.core.accounts())
        .current()
        .is_some_and(|account| account.id == id);
    // The old account's pages and origin must be unavailable before its pages close, as at a switch or sign-out.
    if was_current {
        state.shell.clear_page_storage();
    }
    state.shell.close_remotes(Some(&id));
    // the shell showed it: its sockets and its mirror go before its data, and the shell shows the sign-in
    if was_current {
        state.core.mirror().cancel();
        state.core.sockets().close_all();
        *moqui_lib::sync::lock(&state.open_pending) = None;
    }
    let removed = remove_account(&state, &id);
    if was_current {
        state.load_shell(None);
    }
    removed?;
    Ok(state_json(&state))
}

/// Delete an account here: its entry (so no store of it opens again), then its store, its chat store keys, what was
/// noted of it, and (by the pages, `Cleared`) its browser storage. Every part is tried: a list that cannot be saved is
/// logged and its error answered after the rest is deleted (the account is gone from the list in memory all the same).
/// The device key is the caller's.
fn remove_account(state: &ClientState, id: &str) -> Result<(), String> {
    if moqui_lib::sync::lock(&state.sign_in_ask)
        .open()
        .is_some_and(|asked| asked.account == id)
    {
        state.end_sign_in_ask();
    }
    let saved = {
        let mut accounts = moqui_lib::sync::lock(state.core.accounts());
        accounts.remove(id);
        accounts.save().map_err(|err| err.to_string())
    };
    if let Err(err) = &saved {
        tracing::error!("The account list without {id} was not saved: {err}");
    }
    state.core.vault().removed(id);
    state.core.stores().forget(id);
    // its offline map packages go with its store (plans/archive/Maps-Offline.md §2.4), their downloads cancelled
    state.shell.cancel_package_downloads(id);
    state.core.packages().forget(id);
    // its mesh radio closed, its command key and kept radio key forgotten (plans/archive/Chat-Mesh.md §4.7)
    moqui_client::mesh::forget(&state.core, id);
    if let Err(err) = state.core.keys().forget_chat_store_keys(id) {
        tracing::error!("The chat store keys of {id} were not removed from the key store: {err}");
    }
    state.core.forget_comms_root(id);
    moqui_lib::sync::lock(&state.notice).remove(id);
    moqui_lib::sync::lock(&state.cleared).add(id);
    state.core.mirror().forget(id);
    // what the shell's webview kept of its server's answers goes too
    state.shell.clear_http_cache();
    saved
}

/// A page of the current account's server: `path` on the server (`/qapps/...`), in an app window on the desktop, in
/// the one webview on mobile.
#[tauri::command(async)]
pub fn client_open_remote(app: AppHandle, webview: Webview, nonce: Option<String>, path: String) -> Result<(), String> {
    let state = shell_state(&app, &webview, nonce.as_deref())?;
    state.shell.open_remote(&path)
}

/// An account signed out here (by the user, or the server no longer takes its key): its key forgotten, its pages and
/// sockets closed, and the shell shows the sign-in when it was the current one. A shared account's data and the account
/// itself are deleted ([`modes::forgets_on_sign_out`]); a personal one keeps all, to sign in to again, unless `forget`:
/// its data and the account then go too, as a shared one's do (the user's choice at sign-out, SEC-CLI-08).
pub(crate) fn signed_out_in(state: &ClientState, id: &str, forget: bool) {
    if let Err(err) = state.core.keys().delete(id) {
        tracing::error!("The key of {id} was not removed from the key store: {err}");
    }
    // the vault locks and its device memory goes, whatever signed the account out (the user, a revoked key: V5)
    state.core.vault().signed_out(id);
    // its mesh radio closes and its command key goes; a radio still linked is the user's to unlink on the server
    if moqui_client::mesh::signed_out(&state.core, id) {
        moqui_lib::sync::lock(&state.notice).insert(
            id.to_string(),
            "Your mesh radio is still linked to your account: unlink it in Settings > Chat > Mesh if you no longer use it here."
                .to_string(),
        );
    }
    state.shell.account_signed_out(id);
    state.shell.close_remotes(Some(id));
    let (current, mode) = {
        let accounts = moqui_lib::sync::lock(state.core.accounts());
        let current = accounts.current().is_some_and(|account| account.id == id);
        (current, accounts.get(id).and_then(|account| account.device_mode))
    };
    if current {
        state.core.mirror().cancel();
        state.core.sockets().close_all();
        state.shell.clear_page_storage();
        // a link kept for that account's shell is not the next one's
        *moqui_lib::sync::lock(&state.open_pending) = None;
    }
    if modes::forgets_on_sign_out(mode, state.core.conf().device_mode) {
        tracing::info!("{id} is a shared device's account: its data on this device is deleted");
        if let Err(err) = remove_account(state, id) {
            tracing::error!("The shared account {id} was not removed: {err}");
        }
    } else if forget {
        tracing::info!("{id} signed out with its data on this device deleted, as the user asked");
        if let Err(err) = remove_account(state, id) {
            tracing::error!("The account {id} was not removed: {err}");
        }
    }
    if current {
        state.load_shell(None);
    }
}

/// The current account changed: close the old pages and sockets, cancel a waiting browser sign-in, and load the shell.
pub(crate) fn switched(state: &ClientState) {
    switched_keeping(state, None);
}

/// [`switched`], with `link` the comms screen the new shell is to show (`open_pending`), in place of any kept.
fn switched_keeping(state: &ClientState, link: Option<String>) {
    // no account's vault stays open behind another's pages
    state.core.vault().lock_all();
    *moqui_lib::sync::lock(&state.sso) = None;
    state.end_sign_in_ask();
    // a link kept for the other account's shell, set before the shell loads and asks for it
    *moqui_lib::sync::lock(&state.open_pending) = link;
    state.core.mirror().cancel();
    state.core.sockets().close_all();
    // the offline search's address index is the other account's package (plans/archive/Maps-Offline.md §2.5)
    state.core.packages().drop_address_index(None);
    state.shell.close_remotes(None);
    state.load_shell(None);
}

#[cfg(test)]
#[path = "commands_tests.rs"]
mod tests;
