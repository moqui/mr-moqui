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

//! The current account's local addresses (plans/archive/Chat-Mesh.md §4.8, `moqui_client::lan`): the shell's
//! `client_lan` (`moquiDesktop.shell.lan(action, addresses)`), for a server reached over a routed network with no
//! multicast, where DNS-SD does not find it. The addresses are used only with the pin the account learned over the
//! server's name.

use serde_json::Value;
use tauri::{AppHandle, Webview};

use crate::commands::blocking;
use crate::state;

/// The shell's local addresses of the current account: `action` is `status`, or `set` with `addresses` (each
/// `host:port` or `host`; blank ones dropped, each once). Each answers `{entered, announced, remembered, pinned}`
/// ([`moqui_client::lan::addresses_of`]).
#[tauri::command]
pub async fn client_lan(
    app: AppHandle,
    webview: Webview,
    nonce: Option<String>,
    action: String,
    addresses: Option<Vec<String>>,
) -> Result<Value, String> {
    let core = {
        let state = state(&app)?;
        if !state.shell.is_shell_page(&webview, nonce.as_deref()) {
            return Err("Only the app's shell may do that".to_string());
        }
        std::sync::Arc::clone(&state.core)
    };
    let id = moqui_lib::sync::lock(core.accounts())
        .current()
        .map(|account| account.id.clone())
        .ok_or("No account is signed in")?;
    blocking(move || {
        match action.as_str() {
            "status" => {}
            "set" => core.set_local_addresses(&id, &addresses.unwrap_or_default())?,
            other => return Err(format!("No local address action {other}")),
        }
        core.local_addresses(&id)
            .ok_or_else(|| "The account is not on this device".to_string())
    })
    .await
}
