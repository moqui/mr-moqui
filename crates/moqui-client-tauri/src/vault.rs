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

//! The page's vault in the app (plans/archive/Vault-Instances.md §3.5, §3.6, V5): `moquiDesktop.vault`, which `VaultClient.js`
//! uses in place of its wasm worker when the page runs in the desktop or mobile app. The module runs natively
//! (`moqui_client::vault`), one session per page (the webview's label), and the keys stay in the app's process; the
//! page gets public keys, wraps and the one item it asked for, as from the worker. The app never takes the module from
//! the server: the scheme refuses its files ([`crate::scheme`], best effort by path).
//!
//! **Only a vault screen calls.** Every screen of every app shares the app origin, so a script injected into any of them
//! could otherwise call the vault. The scheme sees each page's documents and screen loads ([`note_request`]), and which
//! document is the window's own by the runtime's mark: a page may call only while its window's top-level document was
//! loaded at a vault screen ([`is_vault_screen`]) and it has loaded no other app screen or frame since but that
//! document's own (the screens above it on its path, which WebrootVue loads with it; the header's components are no
//! app's screens), and its current URL is still a vault screen. Anything else locks that page's session; a new document
//! always starts a fresh one, as a browser's worker goes with its page. The app's init scripts run in the main frame
//! only (Tauri's `for_main_frame_only`), and a same-origin frame could reach its parent's adapter, so loading any frame
//! that is not a vault screen ends the page's right too.
//!
//! - `vault_call`: one op of the module for the calling page, or the app's own `configure`, `lock` (with `forget`, the
//!   device memory goes too) and `revisions_seen`.
//! - `vault_memory`: device memory, `state`, `remember` (`minutes`), `restore` and `forget`. Remember and restore go on
//!   only once the person says so in the app's own native dialog ([`ShellHost::confirm_vault_memory`]), whose words are
//!   the app's, never the page's: a server page's script can reach the IPC with any argument, so nothing the page sends
//!   (a click it reports) counts as the person's consent. The dialog names the account, one shows at a time, none for
//!   half a minute after the person declines ([`MemoryAsking`]), and a restore asks under the account's memory lock,
//!   once it has read a memory kept. A restore asks the server for its half of the key first. On
//!   the phone the Keystore then asks for the lock screen or a biometric at each use; on the desktop the OS key store
//!   opens with the computer's sign-in, so the dialog and that store's access control are what a restore relies on.

use std::cell::RefCell;
use std::collections::HashMap;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

use moqui_client::app::Client;
use moqui_client::vault::server::{MemoryServer, RestMemoryServer};
use moqui_client::vault::{forget_on, now_ms, Restore, MAX_MEMORY_MINUTES};
use serde_json::{json, Value};
use tauri::http::HeaderMap;
use tauri::{AppHandle, Webview};

use crate::commands::blocking;
use crate::scheme::{document_request, MAIN_FRAME_HEADER};
use crate::{state, ClientState, ShellHost, APP_ORIGIN};

/// The screens that run the vault: Commons › Vault and its private contacts, the Vault key settings, BOSS Admin ›
/// Security › Recovery keys, and System › Vaults with its lease dialog. A path is a vault screen when one of its names
/// is one of these.
pub const VAULT_SCREENS: [&str; 5] = ["Vault", "Vaults", "VaultKey", "VaultContacts", "RecoveryKeys"];

/// The file extensions of a screen's component as WebrootVue loads it into a page (`moqui.urlExtensions`).
const SCREEN_EXTENSIONS: [&str; 3] = [".qvt", ".qvue", ".qjs"];

/// The names of a screen's path under the apps (`/qapps/`, `/apps/`), after that first name and with a component file's
/// extension taken off the last ([`SCREEN_EXTENSIONS`]); none for another path, or one given otherwise than as the
/// browser sends it (a `.` or `..` name, a percent-encoded one).
fn screen_names(path: &str) -> Option<Vec<&str>> {
    let bare = path.split(['?', '#']).next().unwrap_or("");
    let mut names: Vec<&str> = bare.split('/').filter(|name| !name.is_empty()).collect();
    if let Some(last) = names.last_mut() {
        if let Some(stem) = SCREEN_EXTENSIONS
            .iter()
            .find_map(|extension| last.strip_suffix(extension))
        {
            *last = stem;
        }
    }
    let under_apps = matches!(names.first(), Some(&"qapps") | Some(&"apps"));
    let plain = names
        .iter()
        .all(|name| !name.is_empty() && *name != "." && *name != ".." && !name.contains('%'));
    (under_apps && plain).then(|| names.split_off(1))
}

/// Whether `path` (no query) is a vault screen's: under the apps (`/qapps/`, `/apps/`) with one of [`VAULT_SCREENS`] among
/// its names, the path given as the browser sends it (no `.` or `..` names, no percent-encoding of them), a screen's
/// component file by its name ([`SCREEN_EXTENSIONS`]).
pub fn is_vault_screen(path: &str) -> bool {
    screen_names(path).is_some_and(|names| names.iter().any(|name| VAULT_SCREENS.contains(name)))
}

/// Whether the screen `path` is above the page's `document` on its path: WebrootVue loads each screen down a page's
/// path, the app's root first (`/apps/Commons.qvt` for `/qapps/Commons/Vault`), and those are the page's own.
fn is_ancestor(path: &str, document: &str) -> bool {
    match (screen_names(path), screen_names(document)) {
        (Some(above), Some(page)) => above.len() < page.len() && page.starts_with(&above),
        _ => false,
    }
}

fn header(headers: &HeaderMap, name: &str) -> String {
    headers
        .get(name)
        .and_then(|value| value.to_str().ok())
        .unwrap_or("")
        .trim()
        .to_ascii_lowercase()
}

/// The page `label`'s webview is gone (its window closed): its vault sessions lock, and its right to call the vault and
/// what the app kept of it (its idle time, its marks of a lock by the app) go with it.
pub fn page_closed(state: &ClientState, label: &str) {
    moqui_lib::sync::lock(&state.vault_pages).remove(label);
    state.core.vault().page_closed(label);
}

/// A request of the page `label` for `path` (no query), as the scheme answers it: a top-level document, which only the
/// runtime's mark tells ([`MAIN_FRAME_HEADER`]), decides whether the page may call the vault (a vault screen) and
/// always starts it locked; a frame's document (any other) or a screen the page
/// loads into itself (WebrootVue's component load) that is not a vault screen ends the page's right and locks it, but
/// for a screen above the vault document on its path ([`is_ancestor`]), which is that page's own, and a component that
/// is no app's screen (the header's, under `/ssstatic/`), which every page loads.
pub fn note_request(state: &ClientState, label: &str, path: &str, headers: &HeaderMap) {
    let accept = header(headers, "accept");
    let top = headers.contains_key(MAIN_FRAME_HEADER);
    let embedded = matches!(header(headers, "sec-fetch-dest").as_str(), "embed" | "object");
    let frame = !top && (embedded || document_request(headers));
    let screen = !top && accept.contains("text/html") && accept.contains("application/javascript");
    if !(top || frame || screen) {
        return;
    }
    // a component that is no app's screen (the header's, `/ssstatic/lib/*.qvue`, on every page) is the page's chrome,
    // not a move to another screen; a frame is always another document
    if screen && !frame && screen_names(path).is_none() {
        return;
    }
    let vault = is_vault_screen(path);
    let own = {
        let mut pages = moqui_lib::sync::lock(&state.vault_pages);
        let own = screen
            && !frame
            && pages
                .get(label)
                .and_then(Option::as_deref)
                .is_some_and(|document| is_ancestor(path, document));
        if top {
            pages.insert(label.to_string(), vault.then(|| path.to_string()));
        } else if !vault && !own {
            pages.insert(label.to_string(), None);
        }
        own
    };
    if top || (!vault && !own) {
        state.core.vault().lock_label(label);
    }
}

/// The account of the calling page, when it may call the vault: a page on the app origin whose document is a vault
/// screen's (see the module's doc), with an account signed in.
fn caller(state: &ClientState, webview: &Webview) -> Result<String, String> {
    let url = webview.url().map_err(|_| "Not a page of the app".to_string())?;
    if url.origin().ascii_serialization() != APP_ORIGIN {
        return Err("Not a page of the app".to_string());
    }
    let label = webview.label();
    let allowed = moqui_lib::sync::lock(&state.vault_pages)
        .get(label)
        .is_some_and(Option::is_some);
    if !allowed || !is_vault_screen(url.path()) {
        moqui_lib::sync::lock(&state.vault_pages).insert(label.to_string(), None);
        state.core.vault().lock_label(label);
        return Err("Only the vault's own screens may use the vault".to_string());
    }
    state
        .host
        .page_account(label)
        .filter(|id| state.core.account(id).is_some())
        .ok_or_else(|| "No account is signed in".to_string())
}

/// End `memory_id` on `account`'s server with its key, when it has one.
fn forget_on_server(core: &Client, account: &str, memory_id: &str) {
    if let Some((account, Some(key))) = core.account(account) {
        forget_on(
            &RestMemoryServer {
                server: &account.server,
                key: &key,
            },
            memory_id,
        );
    }
}

/// One call of the vault module for the calling page.
#[tauri::command]
pub async fn vault_call(app: AppHandle, webview: Webview, op: String, args: Option<Value>) -> Result<Value, String> {
    let state = state(&app)?;
    let id = caller(&state, &webview)?;
    let page = webview.label().to_string();
    let core = Arc::clone(&state.core);
    let args = args.unwrap_or_else(|| json!({}));
    blocking(move || {
        if op == "lock" && args["forget"] == Value::Bool(true) {
            core.vault().lock(&id);
            if let Some(memory_id) = core.vault().forget(&id) {
                forget_on_server(&core, &id, &memory_id);
            }
            return Ok(json!({ "locked": true, "forgotten": true }));
        }
        core.vault().call(&id, &page, &op, args)
    })
    .await
}

/// What the app asks the person before it uses the vault's device memory ([`ShellHost::confirm_vault_memory`]).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum MemoryAsk {
    /// Keep the open personal key on this device for `minutes` (1 to [`MAX_MEMORY_MINUTES`]).
    Remember { minutes: u32 },
    /// Open the personal key from what this device keeps.
    Restore,
}

impl MemoryAsk {
    /// The action's name, as the page names it: `remember` or `restore`.
    pub fn action(self) -> &'static str {
        match self {
            Self::Remember { .. } => "remember",
            Self::Restore => "restore",
        }
    }

    /// The minutes a remember asks for; none for a restore.
    pub fn minutes(self) -> u32 {
        match self {
            Self::Remember { minutes } => minutes,
            Self::Restore => 0,
        }
    }
}

/// The answer to the app's question about the vault's device memory ([`ShellHost::confirm_vault_memory`]).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum MemoryAnswer {
    /// The person confirmed.
    Yes,
    /// The person declined, gave no answer in time, or the dialog failed.
    No,
    /// Nothing was asked: an earlier dialog of the app is still open (the person has not closed it), and no second
    /// one is shown. Not the person's decline.
    Busy,
}

impl From<bool> for MemoryAnswer {
    fn from(yes: bool) -> Self {
        if yes {
            Self::Yes
        } else {
            Self::No
        }
    }
}

/// `minutes` as the app's dialog says it: "15 minutes", "1 hour", "8 hours 30 minutes".
pub fn duration_text(minutes: u32) -> String {
    let unit = |count: u32, one: &str, many: &str| format!("{count} {}", if count == 1 { one } else { many });
    match (minutes / 60, minutes % 60) {
        (0, rest) => unit(rest, "minute", "minutes"),
        (hours, 0) => unit(hours, "hour", "hours"),
        (hours, rest) => format!("{} {}", unit(hours, "hour", "hours"), unit(rest, "minute", "minutes")),
    }
}

/// How long after the person declines the app asks nothing more about the account's device memory, so a page cannot
/// put the dialog up again and again until a tired person says yes.
pub const DECLINE_PAUSE: Duration = Duration::from_secs(30);

/// A restore the device's own prompt did not confirm (the phone's BiometricPrompt cancelled or failed): the key stays
/// shut, and the memory is kept.
pub const NOT_CONFIRMED_ON_DEVICE: &str =
    "The key was not opened from this device: the device's lock or a biometric was not confirmed";

/// The app's dialog of the vault's device memory, kept on the client's state: whether one is showing (one at a time,
/// so a page cannot pile them up), and when the person last declined, by account ([`DECLINE_PAUSE`], on the monotonic
/// clock, which a change of the wall clock does not move).
#[derive(Default)]
pub struct MemoryAsking {
    pub showing: AtomicBool,
    pub declined: Mutex<HashMap<String, Instant>>,
}

/// The longest username the dialog shows, in characters; more is cut with an ellipsis.
const USERNAME_MAX: usize = 40;

/// The account as the app's dialog names it, from the app's own record (never the page): `"john.doe" on
/// moqui.example`. The username is the server's choice, so it is shown quoted and cut at [`USERNAME_MAX`] characters,
/// with only visible characters ([`shown_char`]; others as `?`, line breaks and runs of spaces as one space); the host
/// is the one of the address the person entered, as the URL parser gives it (an international name in its `xn--`
/// form), always shown in full, so no username can hide it or read as more of the dialog's sentence.
pub fn account_text(username: &str, server: &str) -> String {
    let host = tauri::Url::parse(server.trim())
        .ok()
        .and_then(|url| url.host_str().map(str::to_string))
        .unwrap_or_else(|| shown_text(server));
    let user = shown_text(username).replace('"', "'");
    let user = if user.chars().count() > USERNAME_MAX {
        format!("{}…", user.chars().take(USERNAME_MAX - 1).collect::<String>())
    } else {
        user
    };
    match (user.is_empty(), host.is_empty()) {
        (true, _) => host,
        (false, true) => format!("\"{user}\""),
        (false, false) => format!("\"{user}\" on {host}"),
    }
}

/// `text` on one line of visible characters: whitespace and control characters as single spaces, each other character
/// that is not [`shown_char`] as `?`.
fn shown_text(text: &str) -> String {
    text.chars()
        .map(|c| {
            if c.is_whitespace() || c.is_control() {
                ' '
            } else if shown_char(c) {
                c
            } else {
                '?'
            }
        })
        .collect::<String>()
        .split_whitespace()
        .collect::<Vec<_>>()
        .join(" ")
}

/// Whether the dialog shows `c` as it is: an ASCII graphic character, or a letter or digit that is not one of those
/// that draw nothing (the Hangul and halfwidth fillers, the Khmer inherent vowels). Every format character (category
/// Cf: bidi controls, zero-width ones, tags, interlinear annotations, shorthand and musical format controls), mark,
/// symbol and blank such as U+2800 is not.
fn shown_char(c: char) -> bool {
    c.is_ascii_graphic()
        || (c.is_alphanumeric()
            && !matches!(
                c,
                '\u{115f}' | '\u{1160}' | '\u{17b4}' | '\u{17b5}' | '\u{3164}' | '\u{ffa0}'
            ))
}

/// One page's device memory call, run off the async runtime: the vault, the host that asks the person, and whether
/// the page may still call the vault once the person answered (it may have left the vault screens meanwhile).
pub(crate) struct MemoryCall<'a> {
    pub(crate) core: &'a Client,
    pub(crate) shell: &'a dyn ShellHost,
    pub(crate) asking: &'a MemoryAsking,
    pub(crate) account: &'a str,
    pub(crate) page: &'a str,
    pub(crate) still: &'a dyn Fn() -> bool,
}

impl MemoryCall<'_> {
    /// The person's answer to `ask` in the app's own dialog, which names the account: refused within
    /// [`DECLINE_PAUSE`] of the person's last decline for the account, when another of these dialogs is showing,
    /// when they decline (or the dialog fails), or when the page may no longer call the vault.
    fn confirm(&self, ask: MemoryAsk) -> Result<(), String> {
        let paused = moqui_lib::sync::lock(&self.asking.declined)
            .get(self.account)
            .is_some_and(|at| at.elapsed() < DECLINE_PAUSE);
        if paused {
            return Err("This was declined a moment ago: try again in half a minute".to_string());
        }
        if self.asking.showing.swap(true, Ordering::SeqCst) {
            return Err("The app is already asking about the vault key on this device".to_string());
        }
        let who = self
            .core
            .account(self.account)
            .map(|(account, _)| account_text(&account.username, &account.server))
            .unwrap_or_default();
        let answer = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| {
            self.shell.confirm_vault_memory(ask, &who)
        }))
        .unwrap_or(MemoryAnswer::No);
        self.asking.showing.store(false, Ordering::SeqCst);
        match answer {
            MemoryAnswer::Yes => {}
            // nothing was shown: not the person's decline, so no pause, and the page says why
            MemoryAnswer::Busy => {
                return Err("A vault dialog of the app is still open: answer or close it first".to_string());
            }
            MemoryAnswer::No => {
                moqui_lib::sync::lock(&self.asking.declined).insert(self.account.to_string(), Instant::now());
                return Err(match ask {
                    MemoryAsk::Remember { .. } => {
                        "The key was not remembered: it was not confirmed in the app's dialog"
                    }
                    MemoryAsk::Restore => {
                        "The key was not opened from this device: it was not confirmed in the app's dialog"
                    }
                }
                .to_string());
            }
        }
        if !(self.still)() {
            return Err("Only the vault's own screens may use the vault".to_string());
        }
        Ok(())
    }

    /// Remember the page's open personal key for `minutes`, with `server`, once the person confirms. A call with nothing
    /// to ask about (no key store here, no key open, minutes out of range) is refused before any dialog.
    pub(crate) fn remember(&self, minutes: u32, device_name: &str, server: &dyn MemoryServer) -> Result<Value, String> {
        let vault = self.core.vault();
        let state = vault.memory_state_at(self.account, self.page, now_ms());
        if state["available"] != Value::Bool(true) {
            return Err("This device has no key store to remember the key in".to_string());
        }
        if state["open"] != Value::Bool(true) {
            return Err("Open your vault key first".to_string());
        }
        if minutes == 0 || minutes > MAX_MEMORY_MINUTES {
            return Err(format!("Remember the key for 1 to {MAX_MEMORY_MINUTES} minutes"));
        }
        self.confirm(MemoryAsk::Remember { minutes })?;
        vault.remember_at(self.account, self.page, minutes, device_name, server, now_ms())
    }

    /// Open the personal key from device memory into the page, with `server`, once the person confirms; `signed_in`:
    /// whether the account still has its device key here. The vault asks under the account's memory lock, once it
    /// has read a memory kept ([`Vaults::restore_at`]), so one another page's remember records meanwhile is never
    /// opened unasked; with nothing kept, or the account signed out, nothing can open and nothing is asked.
    ///
    /// [`Vaults::restore_at`]: moqui_client::vault::Vaults::restore_at
    pub(crate) fn restore(&self, signed_in: bool, server: &dyn MemoryServer) -> Result<Value, String> {
        let refused = RefCell::new(None);
        let confirm = || match self.confirm(MemoryAsk::Restore) {
            Ok(()) => Some(now_ms()),
            Err(why) => {
                *refused.borrow_mut() = Some(why);
                None
            }
        };
        let restored = self
            .core
            .vault()
            .restore_at(self.account, self.page, signed_in, server, now_ms(), &confirm);
        match restored {
            Restore::Declined => Err(refused
                .take()
                .unwrap_or_else(|| "The key was not opened from this device".to_string())),
            // the device's own prompt (the phone's lock or a biometric) answered no, or was cancelled: said as that,
            // not as a device to unlock, which is what the page shows for the reason "unlock"
            Restore::NeedsUnlock => Err(NOT_CONFIRMED_ON_DEVICE.to_string()),
            other => Ok(other.to_json()),
        }
    }
}

/// Device memory for the calling page: `state`, `remember` (for `minutes`), `restore` or `forget`. Remember and restore
/// go on only once the person confirms in the app's own dialog ([`MemoryCall`]); nothing the page sends stands in for it.
#[tauri::command]
pub async fn vault_memory(
    app: AppHandle,
    webview: Webview,
    action: String,
    minutes: Option<u32>,
) -> Result<Value, String> {
    let state = state(&app)?;
    let id = caller(&state, &webview)?;
    let page = webview.label().to_string();
    let core = Arc::clone(&state.core);
    let shell = Arc::clone(&state.shell);
    let asking = Arc::clone(&state.vault_asking);
    let online = state.shell.network_ready();
    // asked again once the person answered: the page may have left the vault screens while the dialog showed
    let still = {
        let (app, webview, id) = (app.clone(), webview.clone(), id.clone());
        move || crate::state(&app).is_ok_and(|state| caller(&state, &webview).is_ok_and(|now| now == id))
    };
    blocking(move || {
        let call = MemoryCall {
            core: &core,
            shell: shell.as_ref(),
            asking: &asking,
            account: &id,
            page: &page,
            still: &still,
        };
        let vault = core.vault();
        match action.as_str() {
            "state" => Ok(vault.memory_state_at(&id, &page, now_ms())),
            "remember" => {
                if !online {
                    return Err("This app cannot make secure connections on this device".to_string());
                }
                let (account, key) = core.account(&id).ok_or("No account is signed in")?;
                let key = key.ok_or("The account is signed out on this device")?;
                let server = RestMemoryServer {
                    server: &account.server,
                    key: &key,
                };
                call.remember(minutes.unwrap_or(0), &shell.device_name(), &server)
            }
            "restore" => {
                if !online {
                    return Ok(Restore::Unconfirmed("this app cannot make secure connections".to_string()).to_json());
                }
                let (account, key) = core.account(&id).ok_or("No account is signed in")?;
                let server = RestMemoryServer {
                    server: &account.server,
                    key: key.as_deref().unwrap_or(""),
                };
                call.restore(key.is_some(), &server)
            }
            "forget" => {
                let forgotten = vault.forget(&id);
                if let Some(memory_id) = &forgotten {
                    forget_on_server(&core, &id, memory_id);
                }
                Ok(json!({ "forgotten": forgotten.is_some() }))
            }
            _ => Err("No such vault memory action".to_string()),
        }
    })
    .await
}

#[cfg(test)]
#[path = "vault_tests.rs"]
mod tests;
