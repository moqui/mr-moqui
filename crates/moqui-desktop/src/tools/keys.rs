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

//! The app's global keys (plans/archive/Autofill-Tools.md §3.7, §3.9, open point 8): keys the OS gives the app whatever
//! application is in front, through `tauri-plugin-global-shortcut`. By default each takes three modifiers, so no
//! site, no application and no OS shortcut of its own uses it; the user may choose others in the chrome's settings
//! ([`valid`]: two modifiers at least, or a function key, never a typing key), kept in the browser's settings and
//! registered again at once. Where the OS has no global keys (a Wayland desktop without the portal's global
//! shortcuts) registering fails, is logged, and the tray's items stay.

use std::str::FromStr;

use crate::browser::store::Settings;
use tauri::AppHandle;
use tauri_plugin_global_shortcut::{GlobalShortcutExt, Shortcut, ShortcutState};

/// The quick viewer's key.
pub(crate) const QUICK_ACCESS: &str = "CmdOrCtrl+Alt+Shift+V";

/// The call key: mutes and unmutes the main window's call, or with push-to-talk talks while it is held.
pub(crate) const CALL: &str = "CmdOrCtrl+Alt+Shift+M";

/// The fill key: a sign-in into the web tab in front, while the app's window is in front (§3.6).
pub(crate) const FILL: &str = "CmdOrCtrl+Alt+Shift+F";

/// The modifiers a key may name.
const MODIFIERS: [&str; 9] = [
    "CmdOrCtrl",
    "CommandOrControl",
    "Cmd",
    "Command",
    "Super",
    "Ctrl",
    "Control",
    "Alt",
    "Shift",
];

/// Whether `key` may be one of the app's global keys: an accelerator the plugin reads, with at least two modifiers
/// (Shift alone with one other is not enough to keep it off the keys people type), or a function key (F1 to F24)
/// with any. Answers the reason it may not.
pub(crate) fn valid(key: &str) -> Result<(), String> {
    let parts: Vec<&str> = key.split('+').map(str::trim).collect();
    let Some((last, modifiers)) = parts.split_last() else {
        return Err("No key".to_string());
    };
    if modifiers
        .iter()
        .any(|modifier| !MODIFIERS.iter().any(|known| known.eq_ignore_ascii_case(modifier)))
    {
        return Err(format!(
            "{key}: a key is modifiers and one key, as CmdOrCtrl+Alt+Shift+V"
        ));
    }
    let function =
        last.len() >= 2 && last.starts_with(['F', 'f']) && last[1..].parse::<u8>().is_ok_and(|n| (1..=24).contains(&n));
    let strong = modifiers
        .iter()
        .filter(|modifier| !modifier.eq_ignore_ascii_case("Shift"))
        .count();
    if !function && (modifiers.len() < 2 || strong < 1) {
        return Err(format!(
            "{key}: two modifiers at least (one not Shift), so the key is not one people type"
        ));
    }
    Shortcut::from_str(key).map_err(|err| format!("{key}: {err}"))?;
    Ok(())
}

/// Register the app's global keys, as the browser's settings have them.
pub(crate) fn register(app: &AppHandle) {
    if let Err(err) = app.plugin(tauri_plugin_global_shortcut::Builder::new().build()) {
        tracing::warn!("The app has no global keys here: {err}");
        return;
    }
    let settings = crate::browser::root(app)
        .map(|root| {
            crate::browser::store::migrate(&root);
            crate::browser::store::settings(&root)
        })
        .unwrap_or_default();
    register_keys(app, &settings);
}

/// Register the keys of `settings`, after the app's keys registered before are let go: the user chose others.
pub(crate) fn reregister(app: &AppHandle, settings: &Settings) {
    if let Err(err) = app.global_shortcut().unregister_all() {
        tracing::warn!("The app's keys were not let go: {err}");
    }
    register_keys(app, settings);
}

fn register_keys(app: &AppHandle, settings: &Settings) {
    let keys = &settings.keys;
    let registered = app
        .global_shortcut()
        .on_shortcut(keys.quick_access.as_str(), |app, _key, event| {
            if event.state() == ShortcutState::Pressed {
                super::viewer::show(app);
            }
        });
    if let Err(err) = registered {
        tracing::warn!(
            "The quick viewer's key {} is not the app's here: {err}",
            keys.quick_access
        );
    }
    let registered = app
        .global_shortcut()
        .on_shortcut(keys.call.as_str(), |app, _key, event| {
            super::call::key(app, event.state() == ShortcutState::Pressed);
        });
    if let Err(err) = registered {
        tracing::warn!("The call key {} is not the app's here: {err}", keys.call);
    }
    // the fill is a website's: with none in tabs its key stays the other applications'
    if !settings.websites {
        return;
    }
    let registered = app
        .global_shortcut()
        .on_shortcut(keys.fill.as_str(), |app, _key, event| {
            if event.state() == ShortcutState::Pressed {
                crate::browser::chrome::fill_key(app);
            }
        });
    if let Err(err) = registered {
        tracing::warn!("The fill key {} is not the app's here: {err}", keys.fill);
    }
}
