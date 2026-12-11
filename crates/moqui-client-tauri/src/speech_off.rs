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

//! The shell's speech commands in a build without the `speech` feature (`speech.rs`): the same commands, and no model
//! on the device. `speech_models` answers `built: false`, so the shell goes to the server's speech.

use std::path::Path;

use serde_json::{json, Value};
use tauri::{AppHandle, Webview};

const NOT_BUILT: &str = "This app is built without speech on the device";

pub fn install(_app: &AppHandle, _scripts: &Path, _models: &Path) {}

pub fn set_foreground(_app: &AppHandle, _foreground: bool) {}

pub fn shutdown(_app: &AppHandle) {}

/// # Errors
///
/// Always: no speech on the device in this build.
#[tauri::command]
pub async fn speech_transcribe(
    _app: AppHandle,
    _webview: Webview,
    _nonce: Option<String>,
    _audio: String,
    _language: Option<String>,
) -> Result<Value, String> {
    Err(NOT_BUILT.to_string())
}

/// # Errors
///
/// Always: no speech on the device in this build.
#[tauri::command]
pub async fn speech_speak(
    _app: AppHandle,
    _webview: Webview,
    _nonce: Option<String>,
    _text: String,
    _voice: Option<String>,
) -> Result<Value, String> {
    Err(NOT_BUILT.to_string())
}

/// # Errors
///
/// Always: no speech on the device in this build.
#[tauri::command]
#[allow(clippy::too_many_arguments)]
pub async fn speech_speak_stream(
    _app: AppHandle,
    _webview: Webview,
    _nonce: Option<String>,
    _text: String,
    _voice: Option<String>,
    _id: u64,
    _on_audio: tauri::ipc::Channel<String>,
) -> Result<Value, String> {
    Err(NOT_BUILT.to_string())
}

/// Nothing to stop in this build.
#[tauri::command]
pub async fn speech_speak_stop(
    _app: AppHandle,
    _webview: Webview,
    _nonce: Option<String>,
    _id: u64,
) -> Result<(), String> {
    Ok(())
}

/// No models: `built` false.
#[tauri::command]
pub async fn speech_models(
    _app: AppHandle,
    _webview: Webview,
    _nonce: Option<String>,
    _action: Option<String>,
    _id: Option<String>,
    _wifi_only: Option<bool>,
) -> Result<Value, String> {
    Ok(json!({ "built": false, "models": [] }))
}
