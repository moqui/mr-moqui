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

//! Speech on the phone (plans/Machine-Learning.md §2.10, M9; feature `speech`, off by default until the APK's size is
//! judged, D40): dictation and reading aloud by the built-in engine in the app's own process, as the desktop's client
//! mode has them (`moqui_client::speech`, the shell's commands in `moqui_client_tauri::speech`).
//!
//! - **Scripts:** the framework's model scripts and their catalog, staged with the shell's files as `ml/`
//!   (`./moq android`) and so embedded in the app with them; the engine reads a script from a file, so at the start they
//!   are written from the embedded files to `speech/scripts/` in the app's data directory ([`stage_scripts`]), again only
//!   when the app's differ from what is there (a hash of them, `.staged`).
//! - **Models:** `speech/models/` in the app's data directory (no backup), downloaded only when the person asks, with
//!   the choice of unmetered networks only ([`PhoneNetwork`], Android's `ConnectivityManager`).
//! - **The engine** on the CPU alone (`DeviceSpeech::phone`), while the app is in front: [`set_foreground`] from the
//!   lifecycle unloads the models in the background and refuses calls there.

use std::path::{Path, PathBuf};
use std::sync::Arc;

use moqui_client::speech::{DeviceSpeech, Network};
use sha2::{Digest, Sha256};
use tauri::utils::assets::AssetKey;
use tauri::AppHandle;

/// The embedded files' prefix of the framework's model scripts (`target/mobile-shell/ml/`).
const ML_PREFIX: &str = "/ml/";
/// The file in the staged directory that holds the hash of what was staged.
const STAMP: &str = ".staged";

/// Install speech on the device on `app`: the scripts staged from `files` (the shell's embedded files) under `data`,
/// the app's data directory, with the models beside them. Without the scripts (a build with no staged shell), or when
/// they cannot be written, it is not installed and the shell's commands answer that it is not set up.
pub(crate) fn install(app: &AppHandle, files: &dyn tauri::Assets<tauri::DynRuntime>, data: &Path) {
    let dir = data.join("speech");
    let scripts = match stage_scripts(files, &dir.join("scripts")) {
        Ok(Some(scripts)) => scripts,
        Ok(None) => {
            log::info!("Speech on this device: the app carries no model scripts");
            return;
        }
        Err(err) => {
            log::error!("Speech on this device is off: its model scripts were not written: {err}");
            return;
        }
    };
    let speech = DeviceSpeech::phone(&scripts, &dir.join("models"), Arc::new(PhoneNetwork));
    moqui_client_tauri::speech::install_speech(app, speech);
}

/// The app came to the front or went to the background: its models run only while it is in front.
pub(crate) fn set_foreground(app: &AppHandle, foreground: bool) {
    moqui_client_tauri::speech::set_foreground(app, foreground);
}

/// Android's word on the network, for a download kept to unmetered networks: metered when it cannot tell.
struct PhoneNetwork;

impl Network for PhoneNetwork {
    fn metered(&self) -> bool {
        #[cfg(target_os = "android")]
        return crate::android::network_metered().unwrap_or_else(|err| {
            log::warn!("Whether the network is metered was not read; taken as metered: {err}");
            true
        });
        #[cfg(not(target_os = "android"))]
        false
    }
}

/// Write the model scripts among `files` (under [`ML_PREFIX`]) to `dir`, unless what is there is already them (its
/// [`STAMP`]): the directory, or none when the app carries no scripts. A new set is written beside `dir` and then moved
/// into its place, so the engine never reads half of one.
///
/// # Errors
///
/// A script's name that is not a plain relative path, or the files not written.
pub(crate) fn stage_scripts(
    files: &dyn tauri::Assets<tauri::DynRuntime>,
    dir: &Path,
) -> Result<Option<PathBuf>, String> {
    let mut keys: Vec<String> = files
        .iter()
        .filter(|(key, _)| key.starts_with(ML_PREFIX))
        .map(|(key, _)| key.into_owned())
        .collect();
    if keys.is_empty() {
        return Ok(None);
    }
    keys.sort();
    let mut scripts = Vec::with_capacity(keys.len());
    let mut hash = Sha256::new();
    for key in keys {
        let rel = key[ML_PREFIX.len()..].to_string();
        let plain = !rel.is_empty()
            && rel
                .split('/')
                .all(|part| !part.is_empty() && part != "." && part != ".." && !part.contains('\\'));
        if !plain {
            return Err(format!("the script {key} is not a plain path"));
        }
        let body = files
            .get(&AssetKey::from(key.as_str()))
            .ok_or_else(|| format!("the script {key} did not read"))?
            .into_owned();
        hash.update(rel.as_bytes());
        hash.update((body.len() as u64).to_le_bytes());
        hash.update(&body);
        scripts.push((rel, body));
    }
    let stamp: String = hash.finalize().iter().map(|byte| format!("{byte:02x}")).collect();
    if std::fs::read_to_string(dir.join(STAMP)).is_ok_and(|staged| staged.trim() == stamp) {
        return Ok(Some(dir.to_path_buf()));
    }
    let fresh = dir.with_extension("new");
    let old = dir.with_extension("old");
    for leftover in [&fresh, &old] {
        if leftover.exists() {
            std::fs::remove_dir_all(leftover).map_err(|err| format!("{}: {err}", leftover.display()))?;
        }
    }
    let written = |path: &Path, bytes: &[u8]| -> Result<(), String> {
        if let Some(parent) = path.parent() {
            std::fs::create_dir_all(parent).map_err(|err| format!("{}: {err}", parent.display()))?;
        }
        std::fs::write(path, bytes).map_err(|err| format!("{}: {err}", path.display()))
    };
    for (rel, body) in &scripts {
        written(&fresh.join(rel), body)?;
    }
    written(&fresh.join(STAMP), stamp.as_bytes())?;
    if dir.exists() {
        std::fs::rename(dir, &old).map_err(|err| format!("{}: {err}", dir.display()))?;
    }
    std::fs::rename(&fresh, dir).map_err(|err| format!("{}: {err}", dir.display()))?;
    if old.exists() {
        if let Err(err) = std::fs::remove_dir_all(&old) {
            log::warn!(
                "The model scripts staged before were not removed ({}): {err}",
                old.display()
            );
        }
    }
    log::info!("Speech on this device: {} model script file(s) staged", scripts.len());
    Ok(Some(dir.to_path_buf()))
}

#[cfg(test)]
#[path = "speech_tests.rs"]
mod tests;
