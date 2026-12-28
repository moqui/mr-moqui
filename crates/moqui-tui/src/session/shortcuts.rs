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

//! The keys a screen and the apps add (docs/ui/TUI.md, Keys; plans/archive/MR-Upgrade-Framework.md F2 and F4): a screen
//! action's `shortcut`, tried after every other layer so it never takes a key of the scheme, a theme, a list, a field
//! or a component; and the apps' `keymap` go-to chords, `g` then a key.

use crate::forms::{FocusKind, Shortcut};
use std::time::{Duration, Instant};

use crate::keys::{Action, Key, KeyPress};
use crate::link::ShellKey;

use super::shell::terminal_url;
use super::{Message, Overlay, Session};

/// How long `g` waits for a chord's key, and its hint stays on the message line.
const GO_MILLIS: u64 = 3000;

/// `g` waiting for a chord's key: until when, and the overlays open then (one opened or closed since drops the wait).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) struct GoWait {
    until: Instant,
    overlays: usize,
}

/// The name of the app a path is under (`/apps/<name>/...`), empty for none.
pub(super) fn app_of(path: &str) -> &str {
    let rest = path.strip_prefix("/apps/").unwrap_or("");
    rest.split(['/', '?']).next().unwrap_or("")
}

impl Session {
    /// The current app: the first name under `/apps` of the screen's path.
    pub fn current_app(&self) -> &str {
        app_of(self.path())
    }

    /// The go-to chords that act now: the current app's own, then the global ones, the first of each key.
    pub fn go_keys(&self) -> Vec<&ShellKey> {
        let app = self.current_app();
        let mut out: Vec<&ShellKey> = Vec::new();
        let own = self
            .shell
            .keymap
            .iter()
            .filter(|key| !key.is_global() && key.applies_in(app));
        let global = self.shell.keymap.iter().filter(|key| key.is_global());
        for key in own.chain(global) {
            if !out.iter().any(|seen| seen.key == key.key) {
                out.push(key);
            }
        }
        out
    }

    /// Whether `g` was pressed and waits for a chord's key.
    pub fn go_pending(&self) -> bool {
        self.go_wait.is_some_and(|wait| Instant::now() < wait.until)
    }

    /// Whether a wait for a chord's key has run out by `now`.
    pub(super) fn go_wait_over(&self, now: Instant) -> bool {
        self.go_wait.is_some_and(|wait| now >= wait.until)
    }

    /// Drop a wait for a chord's key: its time is up, a click, a screen came.
    pub(super) fn drop_go_wait(&mut self) {
        if self.go_wait.take().is_some() && self.message.text.starts_with("Go to:") {
            self.clear_message();
        }
    }

    /// Whether a screen action's key is free: no key of the keymap (a theme's included) takes it.
    fn key_free(&self, key: char) -> bool {
        self.keys.action(&KeyPress::plain(Key::Char(key))).is_none()
    }

    /// The screen action keys that act now: those of the current scope (the screen, or the open dialog), the first of
    /// each key, without the keys the keymap binds, which keep what they do, and without a field `visible-when` hides.
    pub fn shortcuts(&self) -> Vec<&Shortcut> {
        self.index
            .shortcuts_in(&self.scope())
            .into_iter()
            .filter(|shortcut| self.key_free(shortcut.key) && self.visible(&shortcut.target))
            .collect()
    }

    /// A click on a screen key's entry of the key line: as its key, but from a text field too.
    pub(super) fn click_shortcut(&mut self, key: char) {
        if let Some(shortcut) = self
            .shortcuts()
            .into_iter()
            .find(|shortcut| shortcut.key == key)
            .cloned()
        {
            self.press_shortcut(&shortcut);
        }
    }

    /// The key of a screen action, last of all the layers: it presses the action, as Enter on it would.
    pub(super) fn shortcut_key(&mut self, press: &KeyPress) -> bool {
        let Key::Char(ch) = press.key else {
            return false;
        };
        if !press.is_plain() || self.focused_is_text() {
            return false;
        }
        let Some(shortcut) = self
            .shortcuts()
            .into_iter()
            .find(|shortcut| shortcut.key == ch)
            .cloned()
        else {
            return false;
        };
        self.press_shortcut(&shortcut);
        true
    }

    /// A screen action's key typed in the field a focus-field put the cursor in, while it is empty and untouched: it
    /// presses the action as [`Self::shortcut_key`] does outside a text field. Only the screen's own keys.
    pub(super) fn placed_shortcut(&mut self, press: &KeyPress) -> bool {
        let Key::Char(ch) = press.key else {
            return false;
        };
        if !press.is_plain() {
            return false;
        }
        let Some(shortcut) = self
            .shortcuts()
            .into_iter()
            .find(|shortcut| shortcut.key == ch)
            .cloned()
        else {
            return false;
        };
        self.press_shortcut(&shortcut);
        true
    }

    /// Press a screen action: focus it where it has a stop, then follow the link, open the dialog or submit the form.
    pub(super) fn press_shortcut(&mut self, shortcut: &Shortcut) {
        if shortcut.menu.is_none() {
            self.focus_key(&shortcut.target);
        }
        match shortcut.kind {
            FocusKind::Dialog => self.open_dialog(&shortcut.target),
            FocusKind::Button => self.submit_form_of(&shortcut.target, None, false),
            _ => self.follow_link(&shortcut.target),
        }
    }

    /// The go-to key (`g`): with chords for this app it waits for the next key, and says which there are; without, the
    /// path prompt opens as before. A go-to key with a modifier (Modern's Ctrl+G) opens the prompt at once.
    pub(super) fn start_go(&mut self, press: &KeyPress) {
        let keys = self.go_keys();
        if keys.is_empty() || !press.is_plain() {
            self.open_palette(true);
            return;
        }
        let mut text = String::from("Go to:");
        for key in keys {
            text.push_str(&format!("  {}={}", key.key, key.label));
        }
        text.push_str("  /=Path");
        let until = Instant::now() + Duration::from_millis(GO_MILLIS);
        self.go_wait = Some(GoWait {
            until,
            overlays: self.overlays.len(),
        });
        // a hint, not a message: it is not kept in the history (Alt+M)
        self.message = Message {
            text,
            error: false,
            until: Some(until),
        };
    }

    /// The key after `g`: a chord's key goes there; `/`, `g` or Enter opens the path prompt; Esc leaves it; another
    /// character opens the prompt with it typed. A key with Ctrl or Alt, or a function key, drops the wait and does
    /// what it always does.
    pub(super) fn go_key(&mut self, press: &KeyPress) -> bool {
        let Some(wait) = self.go_wait.take() else {
            return false;
        };
        if self.message.text.starts_with("Go to:") {
            self.clear_message();
        }
        if Instant::now() >= wait.until || wait.overlays != self.overlays.len() {
            return false;
        }
        match &press.key {
            Key::Escape => true,
            Key::Enter => {
                self.open_palette(true);
                true
            }
            Key::Char(ch) if press.is_plain() => {
                // a capital with no chord of its own is its letter's (Caps Lock, which the terminal sends as the capital)
                let keys = self.go_keys();
                let small = press.capital_alone().and_then(|lower| match lower.key {
                    Key::Char(small) => Some(small),
                    _ => None,
                });
                let found = keys
                    .iter()
                    .find(|key| key.key == *ch)
                    .or_else(|| small.and_then(|small| keys.iter().find(|key| key.key == small)))
                    .map(|key| (*key).clone());
                match found {
                    Some(key) => self.run_go_key(&key),
                    None if *ch == '/' || self.keys.action(press) == Some(Action::GoTo) => self.open_palette(true),
                    None => {
                        self.open_palette(true);
                        if let Some(Overlay::Palette(palette)) = self.overlays.last().cloned() {
                            self.palette_key(palette, press);
                        }
                    }
                }
                true
            }
            _ => false,
        }
    }

    fn run_go_key(&mut self, key: &ShellKey) {
        if !key.url.is_empty() {
            self.follow_url(&terminal_url(&key.url));
            return;
        }
        match key.action.as_str() {
            "palette" => self.open_palette(false),
            "quickCreate" => self.open_quick_create(),
            other => self.set_message(format!("The go-to key {} has no screen ({other})", key.key), true),
        }
    }
}

impl Session {
    /// The menu entry's act of a screen action's key.
    pub(super) fn shortcut_act(shortcut: &Shortcut) -> super::MenuAct {
        use super::MenuAct;
        let act = match shortcut.kind {
            FocusKind::Dialog => MenuAct::Dialog(shortcut.target.clone()),
            FocusKind::Button => MenuAct::Submit(shortcut.target.clone()),
            _ => MenuAct::Link(shortcut.target.clone()),
        };
        MenuAct::Key(shortcut.key, Box::new(act))
    }

    /// A button menu's item with its key, when it has one that no key of the keymap takes.
    pub(super) fn keyed(&self, act: super::MenuAct, target: &str) -> super::MenuAct {
        match self
            .index
            .shortcuts
            .iter()
            .find(|shortcut| shortcut.target == target && shortcut.menu.is_some() && self.key_free(shortcut.key))
        {
            Some(shortcut) => super::MenuAct::Key(shortcut.key, Box::new(act)),
            None => act,
        }
    }
}
