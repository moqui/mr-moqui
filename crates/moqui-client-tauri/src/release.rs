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

//! The release check in the shell (plans/Release-Checks.md §2.3, `moqui_client::release_check`): the account menu's
//! Updates (`moquiDesktop.release(action)`), which shows this app's version, the latest release, the last check and the
//! daily switch, checks now and opens the release page; and [`check_if_due`], the daily check an app runs at its
//! start and when it comes back to the front.

use moqui_client::release_check::{self, Report, State, Version};
use serde_json::{json, Value};
use tauri::{AppHandle, Manager, Webview};

use crate::commands::blocking;
use crate::state;

/// The shell's Updates: `action` is `status` (no request), `check` (ask the repository now), `on` or `off` (the daily
/// check). Each answers `{current, latest, newer, enabled, lastCheckMs, page}`, `page` the latest release's page when it
/// is newer; `available` is false in a build with no release repository.
#[tauri::command]
pub async fn client_release(
    app: AppHandle,
    webview: Webview,
    nonce: Option<String>,
    action: String,
) -> Result<Value, String> {
    if !state(&app)?.shell.is_shell_page(&webview, nonce.as_deref()) {
        return Err("Only the app's shell may do that".to_string());
    }
    let dir = app.path().app_config_dir().map_err(|err| err.to_string())?;
    let current = current_version(&app);
    let Some(repository) = release_check::repository() else {
        return Ok(json!({ "available": false, "current": current.to_string() }));
    };
    blocking(move || {
        match action.as_str() {
            "status" => {}
            "check" => {
                release_check::check(&dir, repository, &current, moqui_client::vault::now_ms(), true)
                    .map_err(|err| err.to_string())?;
            }
            "on" | "off" => {
                let mut state = State::load(&dir);
                state.enabled = action == "on";
                state.save(&dir).map_err(|err| err.to_string())?;
            }
            other => return Err(format!("No release check action {other}")),
        }
        Ok(status(&State::load(&dir), repository, &current))
    })
    .await
}

/// The answer of [`client_release`] for `state`.
pub(crate) fn status(state: &State, repository: &str, current: &Version) -> Value {
    let latest = state.latest.as_deref().and_then(|text| Version::parse(text).ok());
    let newer = latest.as_ref().filter(|latest| release_check::newer(current, latest));
    json!({
        "available": true,
        "current": current.to_string(),
        "latest": latest.as_ref().map(Version::to_string),
        "newer": newer.is_some(),
        "enabled": state.enabled,
        "lastCheckMs": (state.last_check_ms > 0).then_some(state.last_check_ms),
        "page": newer.map(|latest| release_check::release_page(repository, latest)),
    })
}

/// This app's version, as its config gives it.
#[must_use]
pub fn current_version(app: &AppHandle) -> Version {
    Version::parse(&app.package_info().version.to_string()).unwrap_or_else(|_| Version::new(0, 0, 0))
}

/// The daily check, when it is due (on, and a day since it last answered): blocking, so on a plain thread. None when it
/// was not due, the build has no release repository, or the repository did not answer (logged).
#[must_use]
pub fn check_if_due(app: &AppHandle) -> Option<Report> {
    let repository = release_check::repository()?;
    let dir = app.path().app_config_dir().ok()?;
    let now = moqui_client::vault::now_ms();
    if !State::load(&dir).due(now) {
        return None;
    }
    match release_check::check(&dir, repository, &current_version(app), now, false) {
        Ok(report) => Some(report),
        Err(err) => {
            tracing::warn!("The daily release check did not answer: {err}");
            None
        }
    }
}

#[cfg(test)]
#[path = "release_tests.rs"]
mod tests;
