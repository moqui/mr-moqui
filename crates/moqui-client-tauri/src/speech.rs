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

//! The shell's commands of speech on the device (plans/archive/Machine-Learning.md §2.10, M9; feature `speech`,
//! `moqui_client::speech`): `speech_transcribe` (dictation), `speech_speak` (reading aloud) and `speech_models` (the
//! speech models: list, download, cancel, remove), each refusing a page that is not the shell
//! ([`crate::ShellHost::is_shell_page`]). The shell's `moqui.speech` calls them through `moquiDesktop.speech`, and uses
//! the device's model first, then the server's speech, then the browser's where the server's conf allows it.
//!
//! The app installs the device's speech once it runs as a client ([`install`]: the framework's model scripts it carries
//! and its models' directory, the desktop's node's own store; the Android app's, [`install_speech`] with
//! `DeviceSpeech::phone`), tells it when it goes to the background and comes back ([`set_foreground`], the phone's) and
//! stops it when it quits ([`shutdown`]). A download is started only by `speech_models` `download`, which the shell
//! sends after the person agreed to the model's size, licence and attribution (on the phone, with whether it waits for
//! an unmetered network: `wifiOnly`). The commands answer model ids, names, sizes, states and licences, never a path.

use std::path::Path;
use std::sync::Arc;

use moqui_client::speech::{self, DeviceSpeech};
use serde_json::{json, Value};
use tauri::{AppHandle, Manager, Webview};

use crate::commands::blocking;
use crate::state;

/// The device's speech, managed on the app while it runs as a client.
pub struct SpeechState {
    pub speech: Arc<DeviceSpeech>,
}

/// Manage the device's speech on `app`: the scripts and catalog of `scripts` (the framework's `ml/`), the models in
/// `models`. Nothing is loaded or fetched until the shell asks.
pub fn install(app: &AppHandle, scripts: &Path, models: &Path) {
    tracing::info!("Speech on this device: models kept in {}", models.display());
    install_speech(app, DeviceSpeech::open(scripts, models));
}

/// Manage `speech` on `app`, made by the app (the phone's: `DeviceSpeech::phone`).
pub fn install_speech(app: &AppHandle, speech: DeviceSpeech) {
    let speech = Arc::new(speech);
    tracing::info!("Speech on this device: {} model(s) offered", speech.models().len());
    app.manage(SpeechState { speech });
}

/// The app came to the front or went to the background (the phone's lifecycle): in the background its models unload
/// and its calls are refused (`DeviceSpeech::set_foreground`).
pub fn set_foreground(app: &AppHandle, foreground: bool) {
    if let Some(state) = app.try_state::<SpeechState>() {
        state.speech.set_foreground(foreground);
    }
}

/// Stop the device's speech with the app: its downloads stop (kept for a resume) and its engine shuts down.
pub fn shutdown(app: &AppHandle) {
    if let Some(state) = app.try_state::<SpeechState>() {
        state.speech.shutdown();
    }
}

/// The device's speech, for a page that is the shell.
fn shell_speech(app: &AppHandle, webview: &Webview, nonce: Option<&str>) -> Result<Arc<DeviceSpeech>, String> {
    let client = state(app)?;
    if !client.shell.is_shell_page(webview, nonce) {
        return Err("Only the app's shell may do that".to_string());
    }
    app.try_state::<SpeechState>()
        .map(|state| Arc::clone(&state.speech))
        .ok_or_else(|| "Speech on this device is not set up".to_string())
}

/// Whether a recording of `base64_len` characters is within the longest the device takes (16-bit samples at 16 kHz in
/// base64), checked before it is decoded.
pub fn recording_fits(base64_len: usize) -> bool {
    base64_len <= (speech::MAX_TRANSCRIBE_SECONDS * speech::TRANSCRIBE_RATE as usize * 2).div_ceil(3) * 4
}

/// What `speech_models` answers: the models and whether the device can run them.
pub fn models_json(speech: &DeviceSpeech) -> Value {
    json!({ "built": true, "models": speech.models() })
}

/// The text of a recording: `audio`, 16-bit little-endian 16 kHz mono samples in base64 (the page decodes and
/// resamples its recording), in `language` when given. Answers `{text, language, model, audioMs, millis}`.
#[tauri::command]
pub async fn speech_transcribe(
    app: AppHandle,
    webview: Webview,
    nonce: Option<String>,
    audio: String,
    language: Option<String>,
) -> Result<Value, String> {
    let speech = shell_speech(&app, &webview, nonce.as_deref())?;
    if !recording_fits(audio.len()) {
        return Err("The recording is too long".to_string());
    }
    blocking(move || {
        let pcm = speech::pcm16_base64(&audio)?;
        let heard = speech.transcribe(pcm, language)?;
        serde_json::to_value(heard).map_err(|error| error.to_string())
    })
    .await
}

/// `text` read aloud in `voice` (one of the model's, else its default): answers `{audio, rate, model, millis,
/// firstMillis}`, the audio a 16-bit 24 kHz mono WAV in base64.
#[tauri::command]
pub async fn speech_speak(
    app: AppHandle,
    webview: Webview,
    nonce: Option<String>,
    text: String,
    voice: Option<String>,
) -> Result<Value, String> {
    let speech = shell_speech(&app, &webview, nonce.as_deref())?;
    if text.len() > speech::MAX_SPEAK_CHARS * 4 {
        return Err("The text is too long".to_string());
    }
    blocking(move || {
        let spoken = speech.speak(&text, voice.as_deref())?;
        Ok(json!({
            "audio": speech::wav16_base64(&spoken.pcm, speech::SPEAK_RATE),
            "rate": speech::SPEAK_RATE,
            "model": spoken.model,
            "millis": spoken.millis,
            "firstMillis": spoken.first_millis,
        }))
    })
    .await
}

/// The readings the page stopped ([`speech_speak_stop`]) while [`speech_speak_stream`] made them, by the page's id; a
/// stream takes its id out as it ends, and the set is kept to the last few.
static STOPPED: std::sync::Mutex<std::collections::BTreeSet<u64>> =
    std::sync::Mutex::new(std::collections::BTreeSet::new());
/// The most stopped ids kept (a stop that came after its reading ended stays until pushed out).
const STOPPED_KEPT: usize = 64;

fn stopped(id: u64) -> bool {
    moqui_lib::sync::lock(&STOPPED).contains(&id)
}

/// `text` read aloud as the model makes it: each piece of audio (16-bit 24 kHz mono samples in base64) sent to
/// `on_audio` as it comes, the first within a fraction of a second, so the page plays it as it is made. `id` is the
/// page's for [`speech_speak_stop`]. Answers `{model, millis, firstMillis, stopped}` once it has all been sent.
#[tauri::command]
#[allow(clippy::too_many_arguments)]
pub async fn speech_speak_stream(
    app: AppHandle,
    webview: Webview,
    nonce: Option<String>,
    text: String,
    voice: Option<String>,
    id: u64,
    on_audio: tauri::ipc::Channel<String>,
) -> Result<Value, String> {
    let speech = shell_speech(&app, &webview, nonce.as_deref())?;
    if text.len() > speech::MAX_SPEAK_CHARS * 4 {
        return Err("The text is too long".to_string());
    }
    blocking(move || {
        let mut gone = false;
        let spoken = speech.speak_frames(&text, voice.as_deref(), &mut |frame| {
            // stopped by the page, or the page is gone: the model stops, and nothing more is sent
            gone = gone || stopped(id) || on_audio.send(speech::pcm16_le_base64(frame)).is_err();
            !gone
        });
        let was_stopped = moqui_lib::sync::lock(&STOPPED).remove(&id) || gone;
        match spoken {
            Ok(spoken) => Ok(json!({
                "model": spoken.model,
                "millis": spoken.millis,
                "firstMillis": spoken.first_millis,
                "stopped": was_stopped,
            })),
            Err(_) if was_stopped => Ok(json!({ "stopped": true })),
            Err(error) => Err(error),
        }
    })
    .await
}

/// Stop the reading [`speech_speak_stream`] makes for the page's `id`.
#[tauri::command]
pub async fn speech_speak_stop(app: AppHandle, webview: Webview, nonce: Option<String>, id: u64) -> Result<(), String> {
    shell_speech(&app, &webview, nonce.as_deref())?;
    let mut ids = moqui_lib::sync::lock(&STOPPED);
    ids.insert(id);
    while ids.len() > STOPPED_KEPT {
        ids.pop_first();
    }
    Ok(())
}

/// The device's speech models: `action` `list` (the default), `download` (asked for by the person, with `id`; with
/// `wifiOnly`, on the phone it waits for an unmetered network), `cancel` or `remove` (with `id`). Answers the list after
/// the action ([`models_json`]).
#[tauri::command]
pub async fn speech_models(
    app: AppHandle,
    webview: Webview,
    nonce: Option<String>,
    action: Option<String>,
    id: Option<String>,
    wifi_only: Option<bool>,
) -> Result<Value, String> {
    let speech = shell_speech(&app, &webview, nonce.as_deref())?;
    blocking(move || {
        let id = id.unwrap_or_default();
        match action.as_deref().unwrap_or("list") {
            "list" => {}
            "download" => speech.download(&id, wifi_only.unwrap_or(false))?,
            "cancel" => {
                speech.cancel(&id);
            }
            "remove" => speech.remove(&id)?,
            other => return Err(format!("No speech model action {other}")),
        }
        Ok(models_json(&speech))
    })
    .await
}

#[cfg(test)]
#[path = "speech_tests.rs"]
mod tests;
