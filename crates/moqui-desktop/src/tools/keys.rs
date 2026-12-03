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

//! The app's global keys (plans/Autofill-Tools.md §3.7, §3.9, open point 8): keys the OS gives the app whatever
//! application is in front, through `tauri-plugin-global-shortcut`. Each takes three modifiers, so no site, no
//! application and no OS shortcut of its own uses it. Where the OS has no global keys (a Wayland desktop without the
//! portal's global shortcuts) registering fails, is logged, and the tray's items stay.

use tauri::AppHandle;
use tauri_plugin_global_shortcut::{GlobalShortcutExt, ShortcutState};

/// The quick viewer's key.
pub(crate) const QUICK_ACCESS: &str = "CmdOrCtrl+Alt+Shift+V";

/// The call key: mutes and unmutes the main window's call, or with push-to-talk talks while it is held.
pub(crate) const CALL: &str = "CmdOrCtrl+Alt+Shift+M";

/// The fill key: a sign-in into the web tab in front, while the app's window is in front (§3.6).
pub(crate) const FILL: &str = "CmdOrCtrl+Alt+Shift+F";

/// Register the app's global keys.
pub(crate) fn register(app: &AppHandle) {
    if let Err(err) = app.plugin(tauri_plugin_global_shortcut::Builder::new().build()) {
        tracing::warn!("The app has no global keys here: {err}");
        return;
    }
    let registered = app.global_shortcut().on_shortcut(QUICK_ACCESS, |app, _key, event| {
        if event.state() == ShortcutState::Pressed {
            super::viewer::show(app);
        }
    });
    if let Err(err) = registered {
        tracing::warn!("The quick viewer's key {QUICK_ACCESS} is not the app's here: {err}");
    }
    let registered = app.global_shortcut().on_shortcut(CALL, |app, _key, event| {
        super::call::key(app, event.state() == ShortcutState::Pressed);
    });
    if let Err(err) = registered {
        tracing::warn!("The call key {CALL} is not the app's here: {err}");
    }
    let registered = app.global_shortcut().on_shortcut(FILL, |app, _key, event| {
        if event.state() == ShortcutState::Pressed {
            crate::browser::chrome::fill_key(app);
        }
    });
    if let Err(err) = registered {
        tracing::warn!("The fill key {FILL} is not the app's here: {err}");
    }
}
