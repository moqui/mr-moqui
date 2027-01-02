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

//! The page bridge: the few native commands the node's pages may call, and the downloads of the window
//! (plans/archive/Mobile-Desktop.md section 4, configuration 1: "notifications, the tray badge and presence, opening external
//! links, and saving files").
//!
//! `bridge.js`, an initialization script of the main window, defines `window.moquiDesktop` over Tauri's invoke on the
//! node's loopback origin; the webroot client calls it where a browser would show a Web Notification or open a window.
//! The commands are declared in the app manifest (`build.rs`), so every app command is checked against the ACL, and
//! the only capability that grants them is the one [`node_started`] adds for the node's exact origin on the main
//! window. Nothing here reads or writes a path the page names, or runs a program named by the page.
//!
//! Saving a file is Chromium's download: a download link, an export link or an attachment response asks for a place
//! with the save dialog ([`on_download`]), with the page's cookies, streamed to disk; a notification says when it is
//! done.

use std::collections::{BTreeSet, HashMap};
use std::sync::{Mutex, OnceLock};

use tauri::ipc::CapabilityBuilder;
use tauri::webview::{DownloadEvent, PermissionKind, PermissionResponse};
use tauri::{AppHandle, Manager, Url, Webview};
use tauri_plugin_notification::NotificationExt;

/// The initialization script of the main window.
pub(crate) const SCRIPT: &str = include_str!("bridge.js");

/// The permissions of the node's origin: the app commands of `build.rs` (`allow-` and the command with `-` for `_`),
/// and the notification plugin's permission check, which its `window.Notification` stand-in asks on every page.
const PERMISSIONS: [&str; 17] = [
    "allow-notify",
    "allow-notify-clear",
    "allow-set-counts",
    "allow-set-presence",
    "allow-open-external",
    "allow-desktop-print",
    "allow-node-setup-secret",
    "allow-secure-screen",
    "allow-capture-sources",
    "allow-capture-choose",
    "allow-capture-overlay",
    "allow-capture-ink",
    "allow-capture-overlay-close",
    "allow-capture-page",
    "allow-call-state",
    "allow-call-status",
    "notification:allow-is-permission-granted",
];

/// The sockets of the node's pages in process (`client::sockets`).
pub(crate) const SOCKET_PERMISSIONS: [&str; 3] = ["allow-socket-open", "allow-socket-send", "allow-socket-close"];

/// The longest title and body of a notification, in characters; more is cut.
const TITLE_MAX: usize = 200;
const BODY_MAX: usize = 1000;
/// The longest URL the page may hand over.
const URL_MAX: usize = 8192;

/// The bridge's state: the node's origin once it listens, and what the tray shows.
#[derive(Default)]
pub(crate) struct Bridge {
    node: OnceLock<Url>,
    tray: Mutex<TrayState>,
    /// The reasons a page holds its window's screen protection for, by the page's webview label ([`secure_screen`]).
    secured: Mutex<HashMap<String, BTreeSet<String>>>,
}

#[derive(Default)]
struct TrayState {
    count: u64,
    presence: Option<&'static str>,
}

/// The bridge on the app: its state, the notification plugin and the commands. The one invoke handler of the app, so
/// it also has the splash page's [`crate::splash::restart_node`] and its seal prompt's `node_unlock_` commands, which
/// only the app's own pages may call (`capabilities/splash.json`).
pub(crate) fn setup(builder: tauri::Builder) -> tauri::Builder {
    builder
        .manage(Bridge::default())
        // the node's seal prompts (src/node/unlock.rs), answered from the splash page
        .manage(crate::node::unlock::Unlock::default())
        .manage(crate::capture::Capture::default())
        .manage(crate::tools::call::Calls::default())
        .manage(crate::browser::Browser::default())
        .manage(crate::browser::chrome::Counts::default())
        .manage(crate::browser::fill::Fills::default())
        .manage(crate::browser::site::SiteState::default())
        .manage(crate::browser::passkey::Passkeys::default())
        .plugin(tauri_plugin_notification::init())
        // the quick viewer's copies, taken off the clipboard after a while (src/tools/viewer.rs)
        .plugin(tauri_plugin_clipboard_manager::init())
        .invoke_handler(tauri::generate_handler![
            notify,
            notify_clear,
            push_check,
            push_test,
            set_counts,
            set_presence,
            open_external,
            crate::printing::host::desktop_print,
            node_setup_secret,
            secure_screen,
            crate::capture::capture_sources,
            crate::capture::capture_choose,
            crate::capture::capture_overlay,
            crate::capture::capture_ink,
            crate::capture::capture_overlay_close,
            capture_page,
            crate::splash::restart_node,
            crate::splash::node_unlock_shown,
            crate::splash::node_unlock_answer,
            crate::splash::node_unlock_save,
            moqui_client_tauri::client_state,
            moqui_client_tauri::client_sign_in,
            moqui_client_tauri::client_send_code,
            moqui_client_tauri::client_sign_out,
            moqui_client_tauri::client_switch_account,
            moqui_client_tauri::client_add_account,
            moqui_client_tauri::client_remove_account,
            moqui_client_tauri::client_open_remote,
            moqui_client_tauri::client_take_open,
            moqui_client_tauri::client_require_sign_in,
            moqui_client_tauri::client_sign_in_closed,
            crate::client::windows::open_in_shell,
            moqui_client_tauri::client_sso_providers,
            moqui_client_tauri::client_sso_start,
            moqui_client_tauri::client_sso_cancel,
            crate::client::sockets::socket_open,
            crate::client::sockets::socket_send,
            crate::client::sockets::socket_close,
            moqui_client_tauri::outbox_add,
            moqui_client_tauri::outbox_list,
            moqui_client_tauri::outbox_kinds,
            moqui_client_tauri::outbox_retry,
            moqui_client_tauri::outbox_discard,
            moqui_client_tauri::outbox_unsent,
            moqui_client_tauri::outbox_mesh,
            moqui_client_tauri::client_mesh,
            moqui_client_tauri::client_lan,
            moqui_client_tauri::client_release,
            moqui_client_tauri::draft_get,
            moqui_client_tauri::draft_list,
            moqui_client_tauri::draft_put,
            moqui_client_tauri::draft_remove,
            moqui_client_tauri::file_save,
            moqui_client_tauri::vault_call,
            moqui_client_tauri::vault_memory,
            moqui_client_tauri::packages_list,
            moqui_client_tauri::packages_download,
            moqui_client_tauri::packages_cancel,
            moqui_client_tauri::packages_delete,
            moqui_client_tauri::packages_status,
            moqui_client_tauri::packages_addresses,
            moqui_client_tauri::speech_transcribe,
            moqui_client_tauri::speech_speak,
            moqui_client_tauri::speech_speak_stream,
            moqui_client_tauri::speech_speak_stop,
            moqui_client_tauri::speech_models,
            crate::tools::viewer::viewer_state,
            crate::tools::viewer::viewer_sign_in,
            crate::tools::viewer::viewer_unlock,
            crate::tools::viewer::viewer_unlock_vault,
            crate::tools::viewer::viewer_restore,
            crate::tools::viewer::viewer_list,
            crate::tools::viewer::viewer_copy,
            crate::tools::viewer::viewer_reveal,
            crate::tools::viewer::viewer_code,
            crate::tools::viewer::viewer_open_vault,
            crate::tools::viewer::viewer_lock,
            crate::tools::viewer::viewer_close,
            crate::tools::call::call_state,
            crate::tools::call::call_status,
            crate::tools::call::call_mini_state,
            crate::tools::call::call_mini_act,
            crate::browser::chrome::browser_state,
            crate::browser::chrome::browser_new_tab,
            crate::browser::chrome::browser_move,
            crate::browser::chrome::browser_place,
            crate::browser::chrome::browser_open,
            crate::browser::chrome::browser_close,
            crate::browser::chrome::browser_select,
            crate::browser::chrome::browser_navigate,
            crate::browser::chrome::browser_go,
            crate::browser::chrome::browser_panel,
            crate::browser::chrome::browser_expand,
            crate::browser::chrome::browser_bookmark,
            crate::browser::chrome::browser_bookmarks,
            crate::browser::chrome::browser_history,
            crate::browser::chrome::browser_clear_history,
            crate::browser::chrome::browser_settings,
            crate::browser::chrome::browser_call,
            crate::browser::chrome::browser_fill_scan,
            crate::browser::chrome::browser_fill,
            crate::browser::chrome::browser_fill_code,
            crate::browser::chrome::browser_fill_text_code,
            crate::browser::chrome::browser_find,
            crate::browser::chrome::browser_find_stop,
            crate::browser::chrome::browser_permission,
            crate::browser::chrome::browser_permissions,
            crate::browser::chrome::browser_permission_forget,
            crate::browser::chrome::browser_auth_matches,
            crate::browser::chrome::browser_auth_fill,
            crate::browser::chrome::browser_auth_answer,
            crate::browser::chrome::browser_keep_places,
            crate::browser::chrome::browser_keep_file,
            crate::browser::chrome::browser_share,
            crate::browser::chrome::browser_assist,
            crate::browser::chrome::browser_passkey,
            crate::browser::chrome::browser_link,
            crate::browser::chrome::browser_fill_add_site,
            crate::browser::chrome::browser_fill_unlock,
            crate::browser::chrome::browser_fill_profile,
            crate::browser::chrome::browser_fill_save,
            crate::browser::chrome::browser_fill_generate,
            crate::browser::chrome::browser_fill_contacts,
            crate::browser::chrome::browser_fill_contact,
            crate::browser::chrome::browser_keep,
            crate::browser::chrome::browser_quick_create
        ])
}

/// The node listens on `url`: its origin may call the commands from now on, and a click on a notification opens the
/// notification's link. Once per run; a node that starts again is on the same port.
pub(crate) fn node_started(app: &AppHandle, url: &Url) {
    let bridge = app.state::<Bridge>();
    if bridge.node.set(url.clone()).is_err() {
        return;
    }
    let origin = url.origin().ascii_serialization();
    if let Err(err) = app.add_capability(capability(&origin)) {
        tracing::error!("The page bridge is off: no capability for {origin}: {err}");
    }
    if let Err(err) = app.add_capability(crate::pages::capability(&origin)) {
        tracing::error!("The pages in tabs have no commands: no capability for {origin}: {err}");
    }
    on_notification_click(app);
}

/// A client of a server (src/client/): its pages' origin is the app windows', where notification links and downloads
/// are; the client adds the capabilities of its own origins.
pub(crate) fn client_started(app: &AppHandle) {
    let _ = app.state::<Bridge>().node.set(crate::client::app_origin());
    on_notification_click(app);
}

/// A click on a notification shows the window and opens the notification's link.
fn on_notification_click(app: &AppHandle) {
    let handle = app.clone();
    let registered = app.notification().on_action(move |performed| {
        if performed.action_id() != "tap" {
            return;
        }
        crate::show_main(&handle);
        // a client's link goes to the shell or to a tab, which comes in front then
        if !crate::client::active(&handle) {
            crate::browser::show_app_page(&handle);
        }
        let link = performed
            .notification()
            .and_then(|notification| notification.extra().get("link"));
        if let Some(link) = link.and_then(|link| link.as_str()) {
            open_in_page(&handle, link);
        }
    });
    if let Err(err) = registered {
        tracing::warn!("Notification clicks are not handled: {err}");
    }
}

/// The capability of the node's pages: the bridge's permissions for `origin` (`http://127.0.0.1:<port>`, any path) on
/// the main window's own webview, and not for the app's own pages. The node in process is on the app scheme
/// (`node::scheme::NODE_ORIGIN`), whose pages Tauri counts as local: its capability names the main webview, whose
/// navigation stays on the node's origin and the app's own pages, and has the sockets too, which the host holds.
///
/// It names the webview, not the window: Tauri grants a command when either label matches, so a capability on the
/// window would cover any child webview put in it, a web tab included (plans/archive/Autofill-Tools.md §3.2 rule 2).
fn capability(origin: &str) -> CapabilityBuilder {
    if origin == crate::node::scheme::NODE_ORIGIN {
        let capability = CapabilityBuilder::new("node-bridge").local(true).webview("main");
        return PERMISSIONS
            .iter()
            .chain(SOCKET_PERMISSIONS.iter())
            .fold(capability, |capability, permission| capability.permission(*permission));
    }
    let capability = CapabilityBuilder::new("node-bridge")
        .remote(origin.to_string())
        .local(false)
        .webview("main");
    PERMISSIONS
        .iter()
        .fold(capability, |capability, permission| capability.permission(*permission))
}

/// What the host evaluates in the main window when it gains or loses the focus, or hides to the tray: the page's
/// `moquiDesktop.windowSeen()` answers it.
pub(crate) fn focus_script(focused: bool) -> String {
    format!("window.__moquiWindowFocused = {focused};")
}

/// Tell Home whether the user sees it: its window `focused`, not hidden to the tray, and no other tab over it, behind
/// which a message or a call would come unseen.
pub(crate) fn tell_focus(app: &AppHandle, focused: bool) {
    let focused = focused && crate::browser::home_shows(app);
    if let Some(window) = app.get_webview("main") {
        if let Err(err) = window.eval(focus_script(focused)) {
            tracing::debug!("The window was not told of its focus: {err}");
        }
    }
}

/// Follow `link` in the main window, through the shell's `moqui.openLink` so the page stays loaded. Only a link on the
/// node's origin; a client's, on its server, in the shell when it bundles the screen, else in an app window.
pub(crate) fn open_in_page(app: &AppHandle, link: &str) {
    let Some(url) = node_link(link, app.state::<Bridge>().node.get()) else {
        return;
    };
    if crate::client::active(app) {
        crate::client::open_page(app, &url);
        return;
    }
    if let Some(window) = app.get_webview("main") {
        let quoted = serde_json::to_string(url.as_str()).unwrap_or_else(|_| "\"/\"".to_string());
        let _ = window.eval(format!(
            "window.moqui && window.moqui.openLink ? window.moqui.openLink({quoted}) : (window.location.href = {quoted})"
        ));
    }
}

/// The notification id of a page's `tag` (a room's `chat-<id>`, a call's `call-<id>`) for `account` (the client's
/// current account; none on a node): the same tag of the same account replaces and removes the same notification, and
/// another account's room of the same id is another (plans/archive/Comms-Messaging.md §7.5). None for no tag.
pub(crate) fn tag_id(account: Option<&str>, tag: Option<&str>) -> Option<i32> {
    let tag = tag.map(str::trim).filter(|tag| !tag.is_empty())?;
    let mut hash: u32 = 0x811c_9dc5;
    for byte in account
        .unwrap_or("")
        .bytes()
        .chain(std::iter::once(b'\n'))
        .chain(tag.bytes())
    {
        hash ^= u32::from(byte);
        hash = hash.wrapping_mul(0x0100_0193);
    }
    Some(i32::try_from(hash % 0x7fff_0000).unwrap_or(0) + 1000)
}

/// The account a page's notification is of: the client's current one (its shell and its app windows), none on a node.
fn notify_account(app: &AppHandle) -> Option<String> {
    let client = app.try_state::<crate::client::Client>()?;
    client.core.current().map(|(account, _)| account.id)
}

/// A native notification. A click shows the window and follows `link` when it is on the node's origin. A `tag` (a
/// room's) replaces the notification of the same tag of the same account: the earlier one is closed first where the
/// platform can (Linux and the BSDs; on macOS and Windows a shown notification stays, `remove_active`).
#[tauri::command]
pub(crate) fn notify(
    app: AppHandle,
    title: String,
    body: Option<String>,
    link: Option<String>,
    tag: Option<String>,
) -> Result<(), String> {
    let title = clip(&title, TITLE_MAX);
    if title.is_empty() {
        return Err("A notification needs a title".to_string());
    }
    let mut builder = app.notification().builder().title(title);
    if let Some(body) = body.map(|body| clip(&body, BODY_MAX)).filter(|body| !body.is_empty()) {
        builder = builder.body(body);
    }
    if let Some(id) = tag_id(notify_account(&app).as_deref(), tag.as_deref()) {
        let _ = app.notification().remove_active(vec![id]);
        builder = builder.id(id);
    }
    let node = app.state::<Bridge>().node.get().cloned();
    if let Some(link) = link.and_then(|link| node_link(&link, node.as_ref())) {
        builder = builder.extra("link", link.as_str());
    }
    builder.show().map_err(|err| err.to_string())
}

/// Remove the notification of `tag` of the current account (a room read: its notification goes, §7.2 rule 3), where
/// the platform can. `up_to`, the message the room was read up to, is the phone's (it keeps a newer message's
/// notification from a push); the desktop's notifications are the page's own, shown from its socket, and the page
/// clears them as it reads (a mark unread clears nothing).
#[tauri::command]
pub(crate) fn notify_clear(app: AppHandle, tag: String, up_to: Option<i64>) -> Result<(), String> {
    let _ = up_to;
    match tag_id(notify_account(&app).as_deref(), Some(&tag)) {
        Some(id) => app
            .notification()
            .remove_active(vec![id])
            .map_err(|err| err.to_string()),
        None => Ok(()),
    }
}

/// The desktop's part of the shell's notification check (plans/archive/Comms-Messaging.md §7.6): whether the platform lets the
/// app notify. The desktop gets its messages by its socket while it runs, so it has no push token, channels or battery
/// optimization: `{platform: desktop, permission, socket: true}`.
#[tauri::command]
pub(crate) fn push_check(app: AppHandle) -> serde_json::Value {
    let permission = app
        .notification()
        .permission_state()
        .map(|state| matches!(state, tauri_plugin_notification::PermissionState::Granted))
        .unwrap_or(false);
    serde_json::json!({ "platform": "desktop", "permission": permission, "socket": true })
}

/// The check's test on the desktop: a notification shown by the app, as its socket's notifications are; how long it
/// took to hand to the platform, in milliseconds.
#[tauri::command]
pub(crate) fn push_test(app: AppHandle, title: String, body: Option<String>) -> Result<serde_json::Value, String> {
    let started = std::time::Instant::now();
    notify(app, title, body, None, Some("moqui-test".to_string()))?;
    Ok(serde_json::json!({ "shownMs": u64::try_from(started.elapsed().as_millis()).unwrap_or(u64::MAX) }))
}

/// The shell's counts (`shellCounts`, each a number): their total on the tray and the dock or launcher badge.
#[tauri::command]
pub(crate) fn set_counts(app: AppHandle, counts: HashMap<String, f64>) {
    // the web tabs' chrome shows them as badges (plans/archive/Autofill-Tools.md §3.3)
    crate::browser::chrome::counts(&app, &counts);
    let total = count_total(&counts);
    let state = {
        let bridge = app.state::<Bridge>();
        let mut tray = moqui_lib::sync::lock(&bridge.tray);
        if tray.count == total {
            return;
        }
        tray.count = total;
        (tray.count, tray.presence)
    };
    if let Some(tray) = app.tray_by_id("main") {
        let _ = tray.set_title(badge(total).as_deref());
        let _ = tray.set_tooltip(Some(tooltip(state.0, state.1)));
    }
    if let Some(window) = app.get_window("main") {
        // macOS and Linux; Windows has an overlay icon instead, not set here
        let _ = window.set_badge_count((total > 0).then(|| total.min(i64::MAX as u64) as i64));
    }
}

/// My own presence (online, away, dnd, offline): on the tray's tooltip.
#[tauri::command]
pub(crate) fn set_presence(app: AppHandle, status: String) -> Result<(), String> {
    let label = presence_label(&status).ok_or_else(|| format!("Not a presence: {}", clip(&status, 40)))?;
    let state = {
        let bridge = app.state::<Bridge>();
        let mut tray = moqui_lib::sync::lock(&bridge.tray);
        tray.presence = Some(label);
        (tray.count, tray.presence)
    };
    if let Some(tray) = app.tray_by_id("main") {
        let _ = tray.set_tooltip(Some(tooltip(state.0, state.1)));
    }
    Ok(())
}

/// Open `url` in the system browser or the handler of its scheme: http, https, mailto, tel and sip, and not the node.
#[tauri::command]
pub(crate) fn open_external(app: AppHandle, url: String) -> Result<(), String> {
    let url = external_url(&url, app.state::<Bridge>().node.get())?;
    crate::open_externally(&url);
    Ok(())
}

/// The setup secret of a sidecar's first administrator, for its window's Login form (`bridge.js`): the sidecar asks
/// every caller for it, its window too, as any account of the computer reaches its loopback port, and only the app and
/// its window have it (plans/archive/Security-Review.md SEC-CLI-101). None for the node in process, whose window needs none.
#[tauri::command]
pub(crate) fn node_setup_secret(app: AppHandle) -> Option<String> {
    let sidecar = crate::node_mode(&app) == Some(crate::node::Mode::Sidecar);
    sidecar
        .then(crate::node::setup_secret)
        .filter(|secret| !secret.is_empty())
        .map(str::to_string)
}

/// Whether the OS can keep a window out of screenshots and screen recording: macOS (`NSWindow.sharingType`) and Windows
/// (`WDA_EXCLUDEFROMCAPTURE`); a Linux desktop cannot, where `bridge.js` offers no `secureScreen`.
const SCREEN_PROTECTION: bool = cfg!(any(target_os = "macos", windows));

/// Screen protection of the asking page's window for the page's `reason` (`viewOnce` while a view-once photo is open, a room's
/// or the app's while such a setting holds), on or off: the window is kept out of screenshots and screen recording while
/// any reason holds it, as the phone's `FLAG_SECURE` (plans/archive/Security-Review.md SEC-CLI-117). Whether it is on now:
/// false where the OS has none, so the page says a screenshot cannot be stopped there.
#[tauri::command]
pub(crate) fn secure_screen(app: AppHandle, webview: Webview, reason: String, on: bool) -> bool {
    let reason = clip(&reason, 100);
    if reason.is_empty() {
        return false;
    }
    {
        let state = app.state::<Bridge>();
        let mut secured = moqui_lib::sync::lock(&state.secured);
        hold(secured.entry(webview.label().to_string()).or_default(), &reason, on);
    }
    protect(&webview.window()) && SCREEN_PROTECTION
}

/// The page `label` goes to the window `to`: that window has the protection the page holds before the page shows there.
pub(crate) fn protect_for(app: &AppHandle, label: &str, to: &tauri::Window) -> Result<(), String> {
    if holds(&moqui_lib::sync::lock(&app.state::<Bridge>().secured), label) {
        to.set_content_protected(true).map_err(|err| err.to_string())?;
    }
    Ok(())
}

/// Protect `window` while any page in it asks for it; answers whether it is.
pub(crate) fn protect(window: &tauri::Window) -> bool {
    let held = protected(window);
    if let Err(err) = window.set_content_protected(held) {
        tracing::warn!("The window's screen protection was not set: {err}");
        return false;
    }
    held
}

/// Whether a page in `window` holds its screen protection.
fn protected(window: &tauri::Window) -> bool {
    let state = window.state::<Bridge>();
    let secured = moqui_lib::sync::lock(&state.secured);
    window.webviews().iter().any(|page| holds(&secured, page.label()))
}

/// Whether the page `label` holds its window's protection for some reason.
pub(crate) fn holds(secured: &HashMap<String, BTreeSet<String>>, label: &str) -> bool {
    secured.get(label).is_some_and(|reasons| !reasons.is_empty())
}

/// The page in the webview `label` goes: it loads again, or its tab closed. Its sockets in the host go, and what it held
/// its window's screen protection for.
pub(crate) fn page_left(app: &AppHandle, label: &str) {
    if let Some(sockets) = app.try_state::<moqui_client::bridge::Sockets>() {
        sockets.close_for(label);
    }
    if let Some(client) = app.try_state::<crate::client::Client>() {
        client.core.sockets().close_for(label);
    }
    let held = moqui_lib::sync::lock(&app.state::<Bridge>().secured).remove(label);
    if held.is_some_and(|reasons| !reasons.is_empty()) {
        if let Some(webview) = app.get_webview(label) {
            protect(&webview.window());
        }
    }
}

/// A picture of the asking page's own webview as it shows now, for Assist (js/WebrootAssistPicture.js, which covers what is
/// kept from AI first): the visible part of the page, or `clip` of it in the page's own CSS pixels. No prompt, as the page
/// can read all it shows; never another page's, another window's or the screen's. Out: `{type, data}`, base64. Refused
/// while the window's screen protection is held ([`secure_screen`]): what it protects is in no picture.
#[tauri::command(async)]
pub(crate) fn capture_page(
    app: AppHandle,
    webview: Webview,
    clip: Option<serde_json::Value>,
) -> Result<serde_json::Value, String> {
    if protected(&webview.window()) {
        return Err("The window is kept out of pictures now".to_string());
    }
    let mut params = serde_json::json!({ "format": "png", "fromSurface": true });
    if let Some(clip) = clip.as_ref().filter(|clip| !clip.is_null()) {
        params["clip"] = page_clip(clip).ok_or("Not a part of the window")?;
    }
    let made = crate::browser::fill::page_devtools(&app, webview)?.call("Page.captureScreenshot", params)?;
    let data = made["data"].as_str().ok_or("The page made no picture")?;
    Ok(serde_json::json!({ "type": "image/png", "data": data }))
}

/// `clip` as DevTools takes it: a place and a size in the page, each a plain number, at most 50,000.
pub(crate) fn page_clip(clip: &serde_json::Value) -> Option<serde_json::Value> {
    let number = |key: &str| {
        clip[key]
            .as_f64()
            .filter(|value| value.is_finite() && (0.0..=50_000.0).contains(value))
    };
    let (x, y, width, height) = (number("x")?, number("y")?, number("width")?, number("height")?);
    (width >= 1.0 && height >= 1.0)
        .then(|| serde_json::json!({ "x": x, "y": y, "width": width, "height": height, "scale": 1 }))
}

/// `reason` held or let go in `reasons`; whether any reason holds the protection now.
pub(crate) fn hold(reasons: &mut BTreeSet<String>, reason: &str, on: bool) -> bool {
    if on {
        reasons.insert(reason.to_string());
    } else {
        reasons.remove(reason);
    }
    !reasons.is_empty()
}

/// Whether `root` is a Comms app's path (the node's `comms@app-root`, `os::conf_comms_root`): `/qapps/` and a path of
/// letters, digits, `_`, `-` and `/`, at most 200 characters.
pub(crate) fn comms_root_valid(root: &str) -> bool {
    root.len() <= 200
        && root.strip_prefix("/qapps/").is_some_and(|rest| {
            !rest.is_empty()
                && !rest.contains("//")
                && rest
                    .chars()
                    .all(|c| c.is_ascii_alphanumeric() || matches!(c, '_' | '-' | '/'))
        })
}

/// The window's downloads: from the node (its URLs, and the page's `blob:` and `data:` links) Chromium asks where with
/// the save dialog, as the destination is left as it suggests; a notification says when one is saved. Anything else is
/// refused (the window shows only the node and the splash page).
pub(crate) fn on_download(webview: Webview, event: DownloadEvent<'_>) -> bool {
    let app = webview.app_handle();
    match event {
        DownloadEvent::Requested { url, .. } => {
            // a client's: from its app windows' origin (the bridge's) or its shell's
            let allowed = download_allowed(&url, app.state::<Bridge>().node.get())
                || (crate::client::active(app) && download_allowed(&url, Some(&crate::client::shell_origin())));
            if !allowed {
                tracing::warn!("Download refused, not from the node: {}", clip(url.as_str(), 200));
            }
            allowed
        }
        DownloadEvent::Finished { path, success, .. } => {
            if let (true, Some(path)) = (success, path) {
                let name = path
                    .file_name()
                    .map(|name| name.to_string_lossy().into_owned())
                    .unwrap_or_default();
                let shown = app
                    .notification()
                    .builder()
                    .title(clip(&format!("Saved {name}"), TITLE_MAX))
                    .body(clip(&path.display().to_string(), BODY_MAX))
                    .show();
                if let Err(err) = shown {
                    tracing::warn!("Saved {}, no notification: {err}", path.display());
                }
            }
            true
        }
        _ => true,
    }
}

/// The camera and microphone of a page (CEF asks on each `getUserMedia`): granted to the app's own pages (the node's,
/// or a client's shell and app windows) for calls, where the OS still asks the user once, and refused to any other
/// page. With no answer CEF's Alloy style (every webview on macOS) would grant them to any page. The other kinds are
/// left to the runtime.
///
/// Capturing the screen (`getDisplayMedia`, and on macOS the app's own picker's request) is for the same pages only:
/// [`crate::capture::answer`].
///
/// The page is told by the request's own origin, which the runtime holds while this runs
/// ([`tauri_runtime_cef::requesting_origin`]), never by `Webview::url`: CEF asks on the UI thread from its message pump,
/// where that blocking getter waits for the loop the same thread runs, and the app froze at a call's first
/// `getUserMedia` (macOS, plans/Mobile-Desktop-Exit-Checks.md MD3-9). No origin is no page of the app's.
pub(crate) fn on_permission(webview: Webview, kind: PermissionKind) -> PermissionResponse {
    let media = matches!(kind, PermissionKind::Camera | PermissionKind::Microphone);
    let capture = matches!(kind, PermissionKind::DisplayCapture);
    if !media && !capture {
        return PermissionResponse::Default;
    }
    let app = webview.app_handle();
    let shell = crate::client::active(app).then(crate::client::shell_origin);
    let origin = tauri_runtime_cef::requesting_origin().and_then(|origin| Url::parse(&origin).ok());
    let allowed = origin
        .as_ref()
        .is_some_and(|url| media_allowed(url, app.state::<Bridge>().node.get(), shell.as_ref()));
    if capture {
        if !allowed {
            tracing::warn!("Screen capture refused to a page off the app's origins");
        }
        return crate::capture::answer(app, &webview, allowed);
    }
    if allowed {
        return PermissionResponse::Allow;
    }
    match origin {
        Some(url) => tracing::warn!("Camera and microphone refused to {}", clip(url.as_str(), 200)),
        None => tracing::warn!("Camera and microphone refused to a request with no origin"),
    }
    PermissionResponse::Deny
}

/// Whether a page at `url` may have the camera and microphone: on the node's origin, or a client's shell's.
pub(crate) fn media_allowed(url: &Url, node: Option<&Url>, shell: Option<&Url>) -> bool {
    matches!(url.scheme(), "http" | "https")
        && [node, shell]
            .into_iter()
            .flatten()
            .any(|origin| origin.origin() == url.origin())
}

/// `text` without control characters, trimmed, at most `max` characters.
pub(crate) fn clip(text: &str, max: usize) -> String {
    let cleaned: String = text.chars().map(|c| if c.is_control() { ' ' } else { c }).collect();
    cleaned
        .trim()
        .chars()
        .take(max)
        .collect::<String>()
        .trim_end()
        .to_string()
}

/// `link` as a URL on the node's origin, or none.
pub(crate) fn node_link(link: &str, node: Option<&Url>) -> Option<Url> {
    let node = node?;
    if link.len() > URL_MAX {
        return None;
    }
    let url = node.join(link.trim()).ok()?;
    (url.origin() == node.origin()).then_some(url)
}

/// `text` as a URL the system may open: http and https off the node, with a host, or mailto, tel and sip.
pub(crate) fn external_url(text: &str, node: Option<&Url>) -> Result<Url, String> {
    if text.len() > URL_MAX {
        return Err("The URL is too long".to_string());
    }
    let url = Url::parse(text.trim()).map_err(|err| format!("Not a URL: {err}"))?;
    match url.scheme() {
        "http" | "https" => {
            if url.host_str().is_none_or(str::is_empty) {
                return Err("The URL has no host".to_string());
            }
            if node.is_some_and(|node| node.origin() == url.origin()) {
                return Err("The URL is on the node; open it in the window".to_string());
            }
            // a client's own origins are the app's, not the web's
            if matches!(url.host_str(), Some("moqui-shell.localhost" | "moqui-app.localhost")) {
                return Err("The URL is the app's own; open it in the app".to_string());
            }
            Ok(url)
        }
        "mailto" | "tel" | "sip" => Ok(url),
        scheme => Err(format!("Not opened outside the app: {scheme}:")),
    }
}

/// Whether the window may download `url`: on the node's origin, a `blob:` of it, or a `data:` URL.
pub(crate) fn download_allowed(url: &Url, node: Option<&Url>) -> bool {
    match url.scheme() {
        "data" => true,
        // a blob URL's origin is that of the URL inside it
        "http" | "https" | "blob" => node.is_some_and(|node| url.origin() == node.origin()),
        _ => false,
    }
}

/// The total of the shell's counts: the whole part of each finite count above zero.
pub(crate) fn count_total(counts: &HashMap<String, f64>) -> u64 {
    counts
        .values()
        .filter(|count| count.is_finite() && **count >= 1.0)
        .fold(0u64, |sum, count| sum.saturating_add(count.min(u64::MAX as f64) as u64))
}

/// The tray's title beside the icon: the total, 99+ above 99, none at zero.
pub(crate) fn badge(total: u64) -> Option<String> {
    match total {
        0 => None,
        1..=99 => Some(total.to_string()),
        _ => Some("99+".to_string()),
    }
}

/// What a presence is called, for the four the chat store gives; none for anything else.
pub(crate) fn presence_label(status: &str) -> Option<&'static str> {
    match status {
        "online" => Some("Online"),
        "away" => Some("Away"),
        "dnd" => Some("Do not disturb"),
        "offline" => Some("Offline"),
        _ => None,
    }
}

/// The tray's tooltip: the app, my presence and the total of the counts.
pub(crate) fn tooltip(total: u64, presence: Option<&str>) -> String {
    let mut text = "MR Moqui".to_string();
    if let Some(presence) = presence {
        text.push_str(" · ");
        text.push_str(presence);
    }
    if total > 0 {
        text.push_str(&format!(" · {total} new"));
    }
    text
}

#[cfg(test)]
#[path = "bridge_tests.rs"]
mod tests;
