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

//! The current account's mesh radio (plans/archive/Chat-Mesh.md §4.7, `moqui_client::mesh`): the shell's `client_mesh`
//! (`moquiDesktop.shell.mesh(action, setting)`: its status, its setting, "Link this radio", keeping its key here and
//! giving it back, the serial ports), and the pages' `outbox_mesh` (`moquiDesktop.outbox.mesh()`: what came by the
//! radio for the calling page's account, with what a composer needs to show the mesh's limit). A build without the
//! `mesh` feature of moqui-client answers that there is no radio.

use moqui_client::account::RadioSetting;
use serde_json::{json, Value};
use tauri::{AppHandle, Webview};

use crate::commands::blocking;
use crate::state;

/// The shell's radio of the current account: `action` is `status`, `set` (with `setting`, or null for none), `link`,
/// `keepKey`, `restoreKey` (with `setting` `{radioName}`, the radio the user confirmed), `ports` or `devices` (with
/// `setting` `{kind}`). Each answers the radio's status, `link` with the link's answer as `linked`, `ports` the serial
/// ports, `devices` the radios of a kind there to choose (`{devices: [{address, name}]}`: the serial ports, or on a
/// phone its USB devices and the Bluetooth radios a scan found, CM10).
#[tauri::command]
pub async fn client_mesh(
    app: AppHandle,
    webview: Webview,
    nonce: Option<String>,
    action: String,
    setting: Option<Value>,
) -> Result<Value, String> {
    let (core, host) = {
        let state = state(&app)?;
        if !state.shell.is_shell_page(&webview, nonce.as_deref()) {
            return Err("Only the app's shell may do that".to_string());
        }
        (std::sync::Arc::clone(&state.core), std::sync::Arc::clone(&state.host))
    };
    let id = moqui_lib::sync::lock(core.accounts())
        .current()
        .map(|account| account.id.clone())
        .ok_or("No account is signed in")?;
    blocking(move || {
        let mut answer = json!({});
        match action.as_str() {
            "status" => {}
            "ports" => return Ok(json!({ "ports": moqui_client::mesh::ports() })),
            "devices" => {
                let kind = setting
                    .as_ref()
                    .and_then(|value| value["kind"].as_str())
                    .unwrap_or_default();
                return moqui_client::mesh::devices(&core, kind);
            }
            "set" => {
                let setting: Option<RadioSetting> = match setting {
                    None | Some(Value::Null) => None,
                    Some(value) => Some(serde_json::from_value(value).map_err(|err| format!("Not a radio: {err}"))?),
                };
                moqui_client::mesh::set_radio(&core, &id, setting)?;
            }
            "link" => answer["linked"] = moqui_client::mesh::link(&core, host.as_ref(), &id)?,
            "keepKey" => moqui_client::mesh::keep_key(&core, &id)?,
            // given only to the radio the user named, as the shell's confirmation showed it
            "restoreKey" => {
                let name = setting
                    .as_ref()
                    .and_then(|value| value["radioName"].as_str())
                    .unwrap_or_default();
                moqui_client::mesh::restore_key(&core, &id, name)?;
            }
            other => return Err(format!("No mesh action {other}")),
        }
        answer["status"] = moqui_client::mesh::status(&core, &id);
        Ok(answer)
    })
    .await
}

/// What came by the radio of the calling page's account, `{messages: [{id, chatRoomId, source, senderName, text,
/// sentAt, heardMs}], mesh: {available, connected, linked, directMax, follows {chatRoomId: tag}, peerRooms}}`: the
/// rooms show the messages beside their own, marked by mesh, and the composer the mesh's limit while it is the path.
#[tauri::command(async)]
pub fn outbox_mesh(app: AppHandle, webview: Webview) -> Result<Value, String> {
    let state = state(&app)?;
    let id = state
        .host
        .page_account(webview.label())
        .filter(|id| state.core.account(id).is_some())
        .ok_or("No account is signed in")?;
    let messages: Vec<Value> = state
        .core
        .with_store(&id, |store| store.mesh_messages(None))
        .unwrap_or_default()
        .into_iter()
        .map(|message| {
            json!({ "id": message.id, "chatRoomId": message.chat_room_id, "source": message.source,
                "senderName": message.sender_name, "text": message.text, "sentAt": message.sent_at,
                "heardMs": message.heard_ms })
        })
        .collect();
    let status = moqui_client::mesh::status(&state.core, &id);
    let mesh = json!({ "available": status["available"], "connected": status["connected"],
        "linked": status["linked"], "directMax": status["directMax"], "follows": status["follows"],
        "peerRooms": status["peerRooms"] });
    Ok(json!({ "messages": messages, "mesh": mesh }))
}
