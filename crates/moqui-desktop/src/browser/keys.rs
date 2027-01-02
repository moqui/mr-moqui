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

//! The keys of the windows and tabs, as a browser's: ⌘ or Ctrl with N for a new window, T for a new tab, W to close, 1 to 8 and 9 for a tab by its place
//! and the last one, and Ctrl+Tab or Ctrl+PageDown for the next, with Shift or PageUp for the one before.
//! Ctrl+Shift with 1 to 9 is the tab by its place too, which a terminal leaves alone as it does Ctrl+Shift+Tab, and with PageUp
//! and PageDown it moves the tab in front one place. A page of the app hears them
//! first and may keep them, as a terminal does its Ctrl+W and the Terminal screen Ctrl+PageUp and PageDown (the runtime's `key_left` hook); a website does not, as in any browser (`site::hooks`).

use tauri::AppHandle;
use tauri_runtime_cef::WebKey;

use super::{Tabs, MAIN};

/// What a key does to a window and its tabs.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum Action {
    NewWindow,
    NewTab,
    CloseTab,
    Next,
    Previous,
    /// The tab at this place, from 0, Home counted.
    At(usize),
    Last,
    /// Move the tab in front one place to the right.
    MoveRight,
    MoveLeft,
}

/// What `key` does; none for a key of the page's.
pub(crate) fn action(key: &WebKey) -> Option<Action> {
    if !key.down || key.alt {
        return None;
    }
    // Control, or Control+Shift, with Tab, PageUp (33) and PageDown (34), and Control+Shift with a number, on every OS
    if key.control && !key.command {
        match (key.key_code, key.shift) {
            (9, false) | (34, false) => return Some(Action::Next),
            (9, true) | (33, false) => return Some(Action::Previous),
            (34, true) => return Some(Action::MoveRight),
            (33, true) => return Some(Action::MoveLeft),
            (code, true) => return place(code),
            _ => {}
        }
    }
    if !key.primary() || key.shift {
        return None;
    }
    match key.key_code {
        78 => Some(Action::NewWindow),
        84 => Some(Action::NewTab),
        87 => Some(Action::CloseTab),
        code => place(code),
    }
}

/// The tab that a number key names: 1 to 8 by its place, 9 the last.
fn place(key_code: i32) -> Option<Action> {
    match key_code {
        49..=56 => Some(Action::At(usize::try_from(key_code - 49).unwrap_or(0))),
        57 => Some(Action::Last),
        _ => None,
    }
}

/// Whether a website too hears this key of the tabs first: Control+Shift with a number, PageUp or PageDown, which editors use (a
/// numbered list, a spreadsheet's next sheet).
pub(crate) fn page_first(key: &WebKey) -> bool {
    key.control && key.shift && (place(key.key_code).is_some() || matches!(key.key_code, 33 | 34))
}

/// The tab that `action` goes to in a window's `tabs`, `home` for the window that has Home (`Some(None)`): around the ends
/// for the next and the one before; none when there is no other.
pub(crate) fn goes_to(tabs: &Tabs, home: bool, action: Action) -> Option<Option<u32>> {
    let places: Vec<Option<u32>> = home
        .then_some(None)
        .into_iter()
        .chain(tabs.tabs.iter().map(|tab| Some(tab.id)))
        .collect();
    let now = places.iter().position(|place| *place == tabs.front)?;
    let to = match action {
        Action::Next => (now + 1) % places.len(),
        Action::Previous => (now + places.len() - 1) % places.len(),
        Action::At(place) => place,
        Action::Last => places.len() - 1,
        Action::NewWindow | Action::NewTab | Action::CloseTab | Action::MoveRight | Action::MoveLeft => return None,
    };
    places.get(to).copied().filter(|_| to != now)
}

/// A key of the webview `label`: done off this thread (CEF's UI thread) when it is one of the tabs'.
pub(crate) fn pressed(app: &AppHandle, label: &str, key: &WebKey) -> bool {
    let Some(action) = action(key) else {
        return false;
    };
    let (app, label) = (app.clone(), label.to_string());
    tauri::async_runtime::spawn(async move {
        use tauri::Manager;
        let window = app
            .get_webview(&label)
            .map_or_else(|| MAIN.to_string(), |webview| webview.window().label().to_string());
        run(&app, &window, action);
    });
    true
}

/// Do `action` in `window`. Closing Home does nothing: it is always there; on macOS ⌘W there closes its window, which
/// hides it, as ⌘W does in any application. Never on the main thread.
pub(crate) fn run(app: &AppHandle, window: &str, action: Action) {
    let (front, to) = {
        let tabs = moqui_lib::sync::lock(&super::browser(app).tabs);
        let tabs = tabs.of(window);
        (
            tabs.and_then(|tabs| tabs.front),
            tabs.and_then(|tabs| goes_to(tabs, window == MAIN, action)),
        )
    };
    match action {
        Action::NewTab => {
            if let Err(err) = crate::pages::open(app, window, None) {
                tracing::info!("No new tab: {err}");
            }
        }
        Action::NewWindow => {
            if let Err(err) = crate::pages::open_window(app, None, None) {
                tracing::info!("No new window: {err}");
            }
        }
        Action::CloseTab => match front {
            Some(id) => super::close(app, id),
            None if cfg!(target_os = "macos") && window == MAIN => {
                if let Some(at) = tauri::Manager::get_window(app, window) {
                    let _ = at.close();
                }
            }
            None => {}
        },
        Action::MoveRight | Action::MoveLeft => {
            moqui_lib::sync::lock(&super::browser(app).tabs)
                .of_mut(window)
                .shift(action == Action::MoveRight);
            super::chrome::tell(app);
        }
        _ => {
            if let Some(to) = to {
                super::select(app, window, to);
            }
        }
    }
}

#[cfg(test)]
#[path = "keys_tests.rs"]
mod tests;
