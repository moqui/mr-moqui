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

//! Web tabs require Chromium's process sandbox (SEC-CLI-103). Use the runtime's startup result. In particular,
//! AppArmor can allow this AppImage to create a user namespace even when the system restricts them by default.

use std::path::Path;

use tauri::{AppHandle, Manager};

/// The file in the app's config directory that says the user was told.
const TOLD_FILE: &str = "sandbox-warned";

/// Send external links to the system browser whenever Chromium runs without its sandbox.
pub(crate) fn web_tabs_allowed() -> bool {
    tauri_runtime_cef::sandbox_enabled()
}

/// Whether the user is yet to be told, in `dir` (the app's config directory); it then notes that they are.
pub(crate) fn first_time(dir: &Path) -> bool {
    first_time_of(dir, TOLD_FILE)
}

/// [`first_time`] of the note whose file in `dir` is `file`.
pub(crate) fn first_time_of(dir: &Path, file: &str) -> bool {
    let told = dir.join(file);
    if told.exists() {
        return false;
    }
    if let Err(err) = std::fs::create_dir_all(dir).and_then(|()| std::fs::write(&told, "1\n")) {
        tracing::warn!("{}: not written, so its note shows again: {err}", told.display());
    }
    true
}

/// What the user is told.
#[cfg(target_os = "linux")]
pub(crate) const NOTE: &str = "MR Moqui is running without Chromium's process sandbox. A flaw in a page could let it \
    access your files. Websites do not open in its tabs and external links open in the system browser. The Flatpak of MR \
    Moqui has Chromium's sandbox. This note shows once.";

#[cfg(not(target_os = "linux"))]
pub(crate) const NOTE: &str = "MR Moqui is running without Chromium's process sandbox. A flaw in a page could let it \
    access your files. Websites do not open in its tabs and external links open in the system browser. This note shows once.";

/// Tell the user once, when this run's Chromium has no sandbox, in a dialog of the OS; logged every run.
pub(crate) fn warn_once(app: &AppHandle) {
    if web_tabs_allowed() {
        return;
    }
    tracing::warn!("Chromium runs without its process sandbox");
    let Ok(dir) = app.path().app_config_dir() else {
        return;
    };
    if !first_time(&dir) {
        return;
    }
    std::thread::spawn(|| {
        let _ = rfd::MessageDialog::new()
            .set_level(rfd::MessageLevel::Warning)
            .set_title("MR Moqui runs without Chromium's sandbox here")
            .set_description(NOTE)
            .set_buttons(rfd::MessageButtons::Ok)
            .show();
    });
}

#[cfg(test)]
mod tests {
    use super::first_time;

    #[test]
    fn web_tabs_stay_off_until_cef_has_started_with_its_sandbox() {
        assert!(!super::web_tabs_allowed());
    }

    /// §3.2 rule 5: the note says that there are no websites in tabs, and where links go.
    #[test]
    fn the_note_says_web_tabs_are_off() {
        assert!(super::NOTE.contains("Websites do not open in its tabs") && super::NOTE.contains("system browser"));
    }

    /// The note shows once a config directory.
    #[test]
    fn the_note_shows_once() {
        let dir = std::env::temp_dir().join(format!("moqui-desktop-sandbox-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        assert!(first_time(&dir));
        assert!(!first_time(&dir));
        assert!(super::first_time_of(&dir, "another-note"), "each note has its own file");
        assert!(!super::first_time_of(&dir, "another-note"));
        std::fs::remove_dir_all(&dir).unwrap();
    }
}
