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

//! The quick viewer (plans/archive/Autofill-Tools.md §3.7): the app's own bundled page (`splash/viewer.html`) in a small window
//! on top of the other applications, from the tray's Quick access or the global key, for a sign-in where a fill cannot
//! work. It is the host's vault session, so it locks with it; it closes itself after a minute with no input, its window
//! is kept out of screen captures, a copied value leaves the clipboard after 30 seconds, and a value is shown only
//! while it is held. Its commands are its own (`viewer_*`), granted to its webview alone.

use std::time::Duration;

use moqui_client::vault::host::HOST_PAGE;
use moqui_client::vault::Restore;
use moqui_client_tauri::vault::{MemoryAnswer, MemoryAsk};
use serde_json::{json, Value};
use tauri::ipc::CapabilityBuilder;
use tauri::webview::NewWindowResponse;
use tauri::{AppHandle, Manager, Url, Webview, WebviewUrl, WebviewWindowBuilder};
use tauri_plugin_clipboard_manager::ClipboardExt;
use zeroize::Zeroizing;

use super::host::{self, host, Host};

/// The viewer's window and webview label.
pub(crate) const VIEWER: &str = "viewer";

/// How long a copied value stays on the clipboard.
pub(crate) const CLIPBOARD_SECONDS: u64 = 30;

/// The viewer's commands, each granted to its webview alone.
pub(crate) const PERMISSIONS: [&str; 12] = [
    "allow-viewer-state",
    "allow-viewer-sign-in",
    "allow-viewer-unlock",
    "allow-viewer-unlock-vault",
    "allow-viewer-restore",
    "allow-viewer-list",
    "allow-viewer-copy",
    "allow-viewer-reveal",
    "allow-viewer-code",
    "allow-viewer-open-vault",
    "allow-viewer-lock",
    "allow-viewer-close",
];

/// The viewer's capability: its commands, to the app's own page in its webview (Tauri counts it as local).
pub(crate) fn capability() -> CapabilityBuilder {
    PERMISSIONS.iter().fold(
        CapabilityBuilder::new("viewer").local(true).webview(VIEWER),
        |capability, permission| capability.permission(*permission),
    )
}

/// The base of the app's own pages in this run: the bundle's, or the dev server's.
fn pages_base(app: &AppHandle) -> Url {
    crate::splash::base_for(app.config().build.dev_url.as_ref().filter(|_| tauri::is_dev()))
}

/// Whether the viewer may go to `url`: its own page only.
pub(crate) fn stays(url: &Url, base: &Url) -> bool {
    url.origin() == base.origin() && url.path() == "/viewer.html"
}

/// Show the viewer, making its window when it has none, in front of the other applications.
pub(crate) fn show(app: &AppHandle) {
    if let Some(window) = app.get_webview_window(VIEWER) {
        let _ = window.show();
        let _ = window.set_focus();
        let _ = window.eval("window.viewerShown && window.viewerShown()");
        return;
    }
    let base = pages_base(app);
    let built = WebviewWindowBuilder::new(app, VIEWER, WebviewUrl::App("viewer.html".into()))
        .title("Quick access")
        .inner_size(420.0, 560.0)
        .min_inner_size(320.0, 360.0)
        .always_on_top(true)
        .skip_taskbar(true)
        .visible(false)
        .center()
        .on_navigation(move |url| stays(url, &base))
        .on_new_window(|_, _| NewWindowResponse::Deny)
        .on_download(|_, _| false)
        .build();
    match built {
        Ok(window) => {
            // what it shows stays out of screen captures and shares (macOS and Windows; Linux has no such setting)
            if let Err(err) = window.set_content_protected(true) {
                tracing::info!("The quick viewer is not kept out of screen captures: {err}");
            }
            let _ = window.show();
            let _ = window.set_focus();
        }
        Err(err) => tracing::error!("The quick viewer did not open: {err}"),
    }
}

/// Only the viewer's own page calls these: its label and its document.
fn caller(webview: &Webview) -> Result<(), String> {
    let app = webview.app_handle();
    let at_home = webview.url().is_ok_and(|url| stays(&url, &pages_base(app)));
    if webview.label() == VIEWER && at_home {
        Ok(())
    } else {
        Err("not the quick viewer".to_string())
    }
}

/// Run `work` off the main thread, as each call may wait on the server.
async fn blocking<T: Send + 'static>(work: impl FnOnce() -> Result<T, String> + Send + 'static) -> Result<T, String> {
    tauri::async_runtime::spawn_blocking(work)
        .await
        .map_err(|err| err.to_string())?
}

fn status_of(host: &Host) -> Value {
    let vaults = host.vaults();
    let mut status = vaults.host_status(&host.account);
    status["who"] = json!(host.who);
    status["node"] = json!(host.is_node());
    status["signedIn"] = json!(host::signed_in(host));
    let memory = vaults.memory_state_at(&host.account, HOST_PAGE, moqui_client::vault::now_ms());
    status["memory"] = json!(memory["available"] == json!(true) && memory["kept"] == json!(true));
    status
}

/// The viewer's state: whose vault, whether the app is signed in (a node mode), whether it is open and what is.
#[tauri::command]
pub(crate) async fn viewer_state(app: AppHandle, webview: Webview) -> Result<Value, String> {
    caller(&webview)?;
    blocking(move || Ok(status_of(&host(&app)?))).await
}

/// Sign the app in to its own node (a node mode only), for the key the tools keep.
#[tauri::command]
pub(crate) async fn viewer_sign_in(
    app: AppHandle,
    webview: Webview,
    username: String,
    password: String,
    code: Option<String>,
) -> Result<Value, String> {
    caller(&webview)?;
    let password = Zeroizing::new(password);
    blocking(move || host::node_sign_in(&app, username.trim(), &password, code.as_deref().unwrap_or("").trim())).await
}

/// Open the personal key with its passphrase, and the vaults it opens.
#[tauri::command]
pub(crate) async fn viewer_unlock(app: AppHandle, webview: Webview, passphrase: String) -> Result<Value, String> {
    caller(&webview)?;
    let passphrase = Zeroizing::new(passphrase);
    blocking(move || {
        let host = host(&app)?;
        let opened = host
            .vaults()
            .host_open_personal(&host.account, host.rest()?, &passphrase);
        host::checked(&host, opened)?;
        Ok(status_of(&host))
    })
    .await
}

/// Open a single-secret vault with its password or generated key.
#[tauri::command]
pub(crate) async fn viewer_unlock_vault(
    app: AppHandle,
    webview: Webview,
    vault_id: String,
    secret: String,
) -> Result<Value, String> {
    caller(&webview)?;
    let secret = Zeroizing::new(secret);
    blocking(move || {
        let host = host(&app)?;
        let opened = host
            .vaults()
            .host_open_vault(&host.account, host.rest()?, &vault_id, &secret);
        host::checked(&host, opened)?;
        Ok(status_of(&host))
    })
    .await
}

/// Open the personal key from what this computer remembers, once the person confirms in the app's own dialog.
#[tauri::command]
pub(crate) async fn viewer_restore(app: AppHandle, webview: Webview) -> Result<Value, String> {
    caller(&webview)?;
    blocking(move || {
        let host = host(&app)?;
        let memory = host::memory_server(&host)?;
        let who = host.who.clone();
        let asking = app.clone();
        let confirm = move || match crate::client::vault_confirm::confirm(&asking, MemoryAsk::Restore, &who) {
            MemoryAnswer::Yes => Some(moqui_client::vault::now_ms()),
            _ => None,
        };
        let restored = host.vaults().restore_at(
            &host.account,
            HOST_PAGE,
            host::signed_in(&host),
            memory.as_ref(),
            moqui_client::vault::now_ms(),
            &confirm,
        );
        if let Restore::Opened(_) = restored {
            let loaded = host.vaults().host_load(&host.account, host.rest()?);
            host::checked(&host, loaded)?;
        }
        let mut status = status_of(&host);
        status["restore"] = restored.to_json();
        Ok(status)
    })
    .await
}

/// The items for `query`; with none, all of them. Each without a secret. The sign-ins for the site of the web tab in
/// front come first, marked `site` (plans/archive/Autofill-Tools.md §3.7), with the site named.
#[tauri::command]
pub(crate) async fn viewer_list(app: AppHandle, webview: Webview, query: Option<String>) -> Result<Value, String> {
    caller(&webview)?;
    blocking(move || {
        let host = host(&app)?;
        let found = host.vaults().host_search(&host.account, query.as_deref().unwrap_or(""));
        let front = crate::browser::front_url(&app);
        let for_site: Vec<(String, String)> = front
            .as_deref()
            .map(|url| host.vaults().host_matches(&host.account, url, url))
            .unwrap_or_default()
            .into_iter()
            .map(|(item, _)| (item.vault_id, item.item_id))
            .collect();
        let site = front.as_deref().and_then(crate::browser::fill::origin_of);
        Ok(json!({ "items": site_first(found, &for_site), "site": site }))
    })
    .await
}

/// `found` with the items of `for_site` (vault and item ids) first, each marked `site`, in their order otherwise.
pub(crate) fn site_first(found: Vec<moqui_client::vault::host::HostItem>, for_site: &[(String, String)]) -> Vec<Value> {
    let (mut first, rest): (Vec<_>, Vec<_>) = found.into_iter().partition(|item| {
        for_site
            .iter()
            .any(|(vault, id)| *vault == item.vault_id && *id == item.item_id)
    });
    first.sort_by_key(|item| {
        for_site
            .iter()
            .position(|(vault, id)| *vault == item.vault_id && *id == item.item_id)
    });
    first
        .iter()
        .map(|item| {
            let mut shown = item.to_json();
            shown["site"] = json!(true);
            shown
        })
        .chain(rest.iter().map(moqui_client::vault::host::HostItem::to_json))
        .collect()
}

/// The value of an item's field: an unmasked one from its summary, a masked one opened for this one use.
/// An operational item's value is read by a reveal (recorded by the server) at this use (AT4).
fn field_value(host: &Host, vault_id: &str, item_id: &str, field: &str) -> Result<Zeroizing<String>, String> {
    let mut item = host
        .vaults()
        .host_item(&host.account, vault_id, item_id)
        .ok_or("The vault is locked, or has no such item")?;
    if item.operational {
        item = host
            .vaults()
            .host_reveal(&host.account, host.rest()?, vault_id, item_id)?;
    }
    let shown = item.shown[field]
        .as_str()
        .map(|value| Zeroizing::new(value.to_string()));
    match shown {
        Some(value) => Ok(value),
        None => host.vaults().host_field(&host.account, vault_id, item_id, field),
    }
}

/// Copy a field's value (or the item's current code, for `field` `code`) to the clipboard, taken off it after
/// [`CLIPBOARD_SECONDS`] if it is still there.
#[tauri::command]
pub(crate) async fn viewer_copy(
    app: AppHandle,
    webview: Webview,
    vault_id: String,
    item_id: String,
    field: String,
) -> Result<Value, String> {
    caller(&webview)?;
    blocking(move || {
        let host = host(&app)?;
        let value = if field == "code" {
            reveal_if_operational(&host, &vault_id, &item_id)?;
            let code = host.vaults().host_code(&host.account, &vault_id, &item_id)?;
            Zeroizing::new(code["code"].as_str().unwrap_or("").to_string())
        } else {
            field_value(&host, &vault_id, &item_id, &field)?
        };
        copy_for_a_while(&app, value)?;
        // a vault others hold records the copy (plans/archive/Autofill-Tools.md §3.4); one the user holds alone sends nothing
        let item = host.vaults().host_item(&host.account, &vault_id, &item_id);
        if let (Some(item), Ok(rest)) = (item, host.rest()) {
            if let Err(err) = host.vaults().host_record_use(rest, &item, "VeItemCopy", None) {
                tracing::warn!("The copy was not recorded in the vault's events: {err}");
            }
        }
        Ok(json!({ "copied": true, "clearsIn": CLIPBOARD_SECONDS }))
    })
    .await
}

/// Put `value` on the clipboard, marked so that clipboard histories leave it out (those that heed the mark), and take
/// it off after [`CLIPBOARD_SECONDS`] unless something else was copied since.
pub(crate) fn copy_for_a_while(app: &AppHandle, value: Zeroizing<String>) -> Result<(), String> {
    app.clipboard()
        .write_secret(value.as_str())
        .map_err(|err| format!("The clipboard did not take it: {err}"))?;
    let app = app.clone();
    std::thread::spawn(move || {
        std::thread::sleep(Duration::from_secs(CLIPBOARD_SECONDS));
        let still = app
            .clipboard()
            .read_text()
            .map(Zeroizing::new)
            .is_ok_and(|now| now.as_str() == value.as_str());
        if still {
            if let Err(err) = app.clipboard().write_text(String::new()) {
                tracing::warn!("A copied vault value was not taken off the clipboard: {err}");
            }
        }
    });
    Ok(())
}

/// A field's value, shown while the person holds Show.
#[tauri::command]
pub(crate) async fn viewer_reveal(
    app: AppHandle,
    webview: Webview,
    vault_id: String,
    item_id: String,
    field: String,
) -> Result<Value, String> {
    caller(&webview)?;
    blocking(move || {
        let host = host(&app)?;
        let value = field_value(&host, &vault_id, &item_id, &field)?;
        Ok(json!({ "value": value.as_str() }))
    })
    .await
}

/// An item's one-time code now, with its seconds left.
#[tauri::command]
pub(crate) async fn viewer_code(
    app: AppHandle,
    webview: Webview,
    vault_id: String,
    item_id: String,
) -> Result<Value, String> {
    caller(&webview)?;
    blocking(move || {
        let host = host(&app)?;
        reveal_if_operational(&host, &vault_id, &item_id)?;
        host.vaults().host_code(&host.account, &vault_id, &item_id)
    })
    .await
}

/// An operational item revealed for this use when its body is not held (AT4).
fn reveal_if_operational(host: &Host, vault_id: &str, item_id: &str) -> Result<(), String> {
    let operational = host
        .vaults()
        .host_item(&host.account, vault_id, item_id)
        .is_some_and(|item| item.operational && !item.revealed);
    if operational {
        host.vaults()
            .host_reveal(&host.account, host.rest()?, vault_id, item_id)?;
    }
    Ok(())
}

/// Open the vault screen in the app's window, on the item when one is named.
#[tauri::command]
pub(crate) async fn viewer_open_vault(
    app: AppHandle,
    webview: Webview,
    vault_id: Option<String>,
    item_id: Option<String>,
) -> Result<(), String> {
    caller(&webview)?;
    let mut path = "/qapps/Commons/Vault".to_string();
    if let (Some(vault), Some(item)) = (vault_id, item_id) {
        let query: String = url::form_urlencoded::Serializer::new(String::new())
            .append_pair("vaultId", &vault)
            .append_pair("itemId", &item)
            .finish();
        path = format!("{path}?{query}");
    }
    crate::show_main(&app);
    crate::bridge::open_in_page(&app, &path);
    Ok(())
}

/// Lock the tools' vault session.
#[tauri::command]
pub(crate) async fn viewer_lock(app: AppHandle, webview: Webview) -> Result<(), String> {
    caller(&webview)?;
    let host = host(&app)?;
    host.vaults().lock_page(&host.account, HOST_PAGE);
    Ok(())
}

/// Close the viewer: its window goes, and with it what the page showed.
#[tauri::command]
pub(crate) async fn viewer_close(webview: Webview) -> Result<(), String> {
    caller(&webview)?;
    if let Some(window) = webview.app_handle().get_webview_window(VIEWER) {
        let _ = window.destroy();
    }
    Ok(())
}
