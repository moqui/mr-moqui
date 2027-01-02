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

//! The mobile app's own commands, beside the shared ones of `moqui_client_tauri`: the way back from a server page to
//! the shell, a comms screen of a server page shown in the shell (an encrypted room, whose crypto device is the
//! shell's), a native notification, a link opened outside the app; and the shell's own: the notification check, the
//! native call, the phone's contacts and their sync with the server's contact books, and the calling account of the
//! phone's dialer. Any page of the app may call the first ones, none reaching more than a page could; the shell's check
//! its page and nonce.

use std::sync::Arc;

use tauri::{AppHandle, Manager, Url};
use tauri_plugin_notification::{NotificationExt, PermissionState};

use crate::host::{server_path, MobileHost};

/// The longest title and body of a notification, in characters; more is cut.
const TITLE_MAX: usize = 200;
const BODY_MAX: usize = 1000;
/// The longest URL a page may hand over.
const URL_MAX: usize = 8192;

fn host(app: &AppHandle) -> Result<Arc<MobileHost>, String> {
    app.try_state::<Arc<MobileHost>>()
        .map(|host| Arc::clone(&host))
        .ok_or_else(|| "Not a client of a server".to_string())
}

/// Show the shell again (a server page's back to the app).
#[tauri::command(async)]
pub(crate) fn client_show_shell(app: AppHandle) -> Result<(), String> {
    let host = host(&app)?;
    host.navigate(&moqui_client_tauri::shell_url(None, None));
    Ok(())
}

/// A server page's "Open in Chat" (an encrypted room or call): `path`, a screen of the current account's comms app,
/// kept for the shell to show (`client_take_open`) and the shell shown.
#[tauri::command(async)]
pub(crate) fn open_in_shell(app: AppHandle, path: String) -> Result<(), String> {
    let host = host(&app)?;
    let state = moqui_client_tauri::state(&app)?;
    let id = host.signed_in().ok_or("No account is signed in")?;
    let path = server_path(&path)?;
    let root = state.core.comms_root_of(&id);
    if !under(path, &root) {
        return Err(format!("The app does not show {path}"));
    }
    state.keep_open(path.to_string());
    host.navigate(&moqui_client_tauri::shell_url(None, None));
    Ok(())
}

/// Whether `path` (with a query) is under the comms app at `root`.
pub(crate) fn under(path: &str, root: &str) -> bool {
    let bare = path.split_once('?').map_or(path, |(bare, _)| bare);
    let root = root.trim_end_matches('/');
    !root.is_empty() && bare.strip_prefix(root).is_some_and(|rest| rest.starts_with('/'))
}

/// The notification id of a page's `tag` (a room's `chat-<id>`, a call's `call-<id>`) for `account`: the same tag of
/// the same account replaces and removes the same notification, and another account's room of the same id is another
/// notification (plans/archive/Comms-Messaging.md §7.5). None for no tag: a notification of its own.
pub(crate) fn tag_id(account: Option<&str>, tag: Option<&str>) -> Option<i32> {
    let tag = tag.map(str::trim).filter(|tag| !tag.is_empty())?;
    // FNV-1a, kept positive and clear of the ids Android's own notifications of the app use (below 1000)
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

/// The tag that clears every room's notification of the account (the page's Mark all read).
#[cfg_attr(not(target_os = "android"), allow(dead_code))]
pub(crate) const CHAT_ALL_TAG: &str = "chat-*";

/// The room of a chat tag (`chat-<room>`): none for another tag.
#[cfg_attr(not(target_os = "android"), allow(dead_code))]
pub(crate) fn chat_room_of(tag: &str) -> Option<&str> {
    tag.trim().strip_prefix("chat-").and_then(crate::calls::call_id)
}

/// What a read clears of the native code's chat notifications (`ChatNotifications.clearRoom`): every room of the account
/// (`*`, Mark all read: each up to its newest), or one room up to `up_to`, the message it was read up to (0: not known,
/// up to its newest), so a newer message's notification stays and nothing at or below it shows again. None for a tag
/// that is no room's.
#[cfg_attr(not(target_os = "android"), allow(dead_code))]
pub(crate) fn chat_clear_of(tag: &str, up_to: Option<i64>) -> Option<(&str, i64)> {
    if tag.trim() == CHAT_ALL_TAG {
        return Some(("*", 0));
    }
    chat_room_of(tag).map(|room| (room, up_to.filter(|seq| *seq > 0).unwrap_or(0)))
}

/// The title of a page's notification (SEC-CLI-119), which shows as the app's own: the shell's (`from_shell`, by its
/// page and nonce) as it gave it; any other page's after the host of the server its pages were opened for (`server`),
/// so a page of one account's server cannot speak as the app or as another server.
pub(crate) fn notification_title(title: &str, from_shell: bool, server: Option<&str>) -> String {
    if from_shell {
        return title.to_string();
    }
    let server = server
        .map(str::trim)
        .filter(|server| !server.is_empty())
        .unwrap_or("A server page");
    format!("{server}: {title}")
}

/// A native notification: `title`, and `body`, replacing the one of the same `tag` of the account signed in; a tap
/// shows the app at `link` when it is a path of the account's server (`notification_opened`), which the notification
/// carries with the account and the app's signature of both (SEC-CLI-88). Without the notification permission it
/// fails and never asks (SEC-CLI-120): any server page may call it, and Android's question comes with its reason once
/// an account signs in (`MainActivity.askForCallsOnce`) or from the notification check's fix. A server page's title
/// names its server (`notification_title`); the shell's carries its nonce.
#[tauri::command(async)]
pub(crate) fn notify(
    app: AppHandle,
    webview: tauri::Webview,
    title: String,
    body: Option<String>,
    link: Option<String>,
    tag: Option<String>,
    nonce: Option<String>,
) -> Result<(), String> {
    let title = clip(&title, TITLE_MAX);
    if title.is_empty() {
        return Err("A notification needs a title".to_string());
    }
    let (account, from_shell, server) = match host(&app) {
        Ok(host) => (
            host.signed_in(),
            moqui_client_tauri::ShellHost::is_shell_page(host.as_ref(), &webview, nonce.as_deref()),
            host.page.app_server(),
        ),
        Err(_) => (None, false, None),
    };
    let title = notification_title(&title, from_shell, server.as_deref());
    let notification = app.notification();
    if notification
        .permission_state()
        .is_ok_and(|state| state != PermissionState::Granted)
    {
        return Err("Notifications are off for this app".to_string());
    }
    let mut builder = notification.builder().title(title);
    if let Some(body) = body.map(|body| clip(&body, BODY_MAX)).filter(|body| !body.is_empty()) {
        builder = builder.body(body);
    }
    if let Some(id) = tag_id(account.as_deref(), tag.as_deref()) {
        builder = builder.id(id);
    }
    if let Some(path) = link.as_deref().and_then(|link| server_path(link).ok()) {
        // the activity is exported, and the notification plugin takes any app's intent with its extras as a tap: the
        // link opens only with the app's signature of it and its account (`tapped_path`, SEC-CLI-88)
        match (account.as_deref(), link_key(&app)) {
            (Some(account), Some(key)) => {
                builder = builder
                    .extra("link", path)
                    .extra("account", account)
                    .extra("sig", crate::calls::notify_signature(&key, account, path));
            }
            _ => log::info!("A page's notification with no account or link key: its tap only shows the app"),
        }
    }
    builder.show().map_err(|err| err.to_string())
}

/// The app's key for its own links (`native::link_key`), when the client is made.
fn link_key(app: &AppHandle) -> Option<Vec<u8>> {
    let state = moqui_client_tauri::state(app).ok()?;
    crate::native::link_key(&state.core)
}

/// Remove the notification of `tag` of the account signed in (a room read here or on another device, up to `up_to`,
/// the message read: its notification goes, §7.2 rule 3): the page's own, and a room's the native code shows from a
/// push (`ChatNotifications.clear`, which keeps a newer message's; the server sends no clear to the device that read).
#[tauri::command(async)]
pub(crate) fn notify_clear(app: AppHandle, tag: String, up_to: Option<i64>) -> Result<(), String> {
    let account = host(&app).ok().and_then(|host| host.signed_in());
    #[cfg(target_os = "android")]
    if let Some(account) = account.as_deref() {
        // every room of the account (Mark all read), or one room up to the message read
        if let Some((room, seq)) = chat_clear_of(&tag, up_to) {
            // the page's word is held to the newest message the app knows (`RoomOrder.read`)
            let known = moqui_client_tauri::state(&app)
                .ok()
                .and_then(|state| {
                    let newest = |store: &moqui_client::store::Store| moqui_client::offline::newest_seq(store, room);
                    state.core.with_store(account, newest).flatten()
                })
                .unwrap_or(0);
            crate::android::chat_clear(account, room, seq, known)?;
        }
    }
    #[cfg(not(target_os = "android"))]
    let _ = up_to;
    let Some(id) = tag_id(account.as_deref(), Some(&tag)) else {
        return Ok(());
    };
    app.notification()
        .remove_active(vec![id])
        .map_err(|err| err.to_string())
}

/// The room the shell shows now (none: no room): its pushes show no notification while the app is in front, as the
/// server sends none to a room read (plans/archive/Comms-Messaging.md §7.5). The shell's page only, by its nonce (SEC-CLI-97);
/// the room the shell left goes with its page (`MobileHost::page_gone`), as a `null` sent while it leaves has no nonce.
#[tauri::command(async)]
pub(crate) fn chat_room_shown(
    app: AppHandle,
    webview: tauri::Webview,
    nonce: Option<String>,
    room: Option<String>,
) -> Result<(), String> {
    let host = host(&app)?;
    // the shell's comms screens only: a server's page cannot hide a room's notifications
    if !moqui_client_tauri::ShellHost::is_shell_page(host.as_ref(), &webview, nonce.as_deref()) {
        return Err("Not the shell's page".to_string());
    }
    let account = host.signed_in().unwrap_or_default();
    let room = room.as_deref().and_then(crate::calls::call_id).unwrap_or("");
    #[cfg(target_os = "android")]
    return crate::android::chat_room_shown(&account, room);
    #[cfg(not(target_os = "android"))]
    {
        log::info!("The room shown: {account}/{room}");
        Ok(())
    }
}

/// A tap on a notification of `notify`, with its extras `link`, `account` and `sig`: the app shows the link (a path of
/// the account's server) in the shell only when this app signed it for the current account ([`tapped_path`]); else the
/// tap only shows the app, which Android has done. Any app can send the exported activity such a tap (SEC-CLI-88).
#[cfg_attr(not(mobile), allow(dead_code))]
pub(crate) fn notification_opened(app: &AppHandle, link: Option<&str>, account: Option<&str>, sig: Option<&str>) {
    let (Some(link), Ok(host)) = (link, host(app)) else {
        return;
    };
    let current = host.signed_in();
    let path = link_key(app).and_then(|key| tapped_path(&key, current.as_deref(), Some(link), account, sig));
    match path {
        Some(path) => host.open_shell_path(path),
        // the path is not logged: it may hold a token (SEC-CLI-112)
        None => {
            log::warn!("moqui-mobile: a notification's tap the app did not sign for the current account opens no page")
        }
    }
}

/// The server path a tap on a page's notification opens (SEC-CLI-88): its `link`, when `sig` is this app's signature
/// (with its link `key`) of `account` and that path and `account` is the current one (`current`); none for a tap
/// another app made up, a changed link, or an account signed out or not current, whose tap only shows the app. Links
/// may be any server path (MoquiLib's notifications link anywhere), so the signature is what is checked.
#[cfg_attr(not(mobile), allow(dead_code))]
pub(crate) fn tapped_path<'a>(
    key: &[u8],
    current: Option<&str>,
    link: Option<&'a str>,
    account: Option<&str>,
    sig: Option<&str>,
) -> Option<&'a str> {
    let path = server_path(link?).ok()?;
    let account = account?;
    if current != Some(account) {
        return None;
    }
    let expected = crate::calls::notify_signature(key, account, path);
    crate::calls::signature_matches(&expected, sig?).then_some(path)
}

/// The phone's notification state for the shell's check screen (plans/archive/Comms-Messaging.md §7.6): the native code's
/// (`permission`, `channels`, `batteryOptimized`, `fullScreen`, `lastPushDate`, `lastPushKind`, `fcm`), whether the
/// push token is registered with the current account's server (`registered`), and the current account's contacts sync
/// (`contactsSync`, [`contacts_sync_state`]'s). The shell's page only, by its nonce (SEC-CLI-97).
#[tauri::command(async)]
pub(crate) fn push_check(
    app: AppHandle,
    webview: tauri::Webview,
    nonce: Option<String>,
) -> Result<serde_json::Value, String> {
    let host = host(&app)?;
    if !moqui_client_tauri::ShellHost::is_shell_page(host.as_ref(), &webview, nonce.as_deref()) {
        return Err("Not the shell's page".to_string());
    }
    let mut state = native_state()?;
    let account = host.signed_in();
    let registered = account
        .as_deref()
        .is_some_and(|account| crate::native::push_registered(host.client_dir(), account));
    state["registered"] = registered.into();
    state["platform"] = "android".into();
    // the contacts sync's row (plans/archive/Comms-Messaging2.md §4): only for an account whose server has contact books
    if let (Some(account), Ok(client)) = (account.as_deref(), moqui_client_tauri::state(&app)) {
        state["contactsSync"] = contacts_state(&client.core, account);
    }
    // the phone APK's rows (plans/archive/Comms-Messaging2.md §2, §3, [`sim_state`]'s): only in a build with one of its parts
    if crate::sim::SMS_BUILT || crate::sim::DIALER_BUILT {
        state["sim"] = crate::sim::state(account.as_deref());
    }
    Ok(state)
}

/// Open the system's screen that fixes one item of the check (`notifications`, `channels`, `battery`, `fullScreen`).
/// The shell's page only, by its nonce: `firebase` takes back every UnifiedPush instance (SEC-CLI-97).
#[tauri::command(async)]
pub(crate) fn push_check_fix(
    app: AppHandle,
    webview: tauri::Webview,
    nonce: Option<String>,
    what: String,
) -> Result<(), String> {
    let host = host(&app)?;
    if !moqui_client_tauri::ShellHost::is_shell_page(host.as_ref(), &webview, nonce.as_deref()) {
        return Err("Not the shell's page".to_string());
    }
    if !matches!(
        what.as_str(),
        "notifications"
            | "channels"
            | "battery"
            | "fullScreen"
            | "distributor"
            | "firebase"
            | "callingAccounts"
            | "contacts"
            | "location"
    ) {
        return Err(format!("Nothing to fix: {what}"));
    }
    #[cfg(target_os = "android")]
    return crate::android::push_check_fix(&what);
    #[cfg(not(target_os = "android"))]
    Err("Not on a phone".to_string())
}

/// The check screen's "Send a test notification": the current account's server pushes one to this phone through the
/// full path (§7.6). Its answer `{ackIdList, queuedDate, reasonCode}`; the screen then watches `push_check`'s
/// `lastPushDate` for it. The shell's page only, by its nonce (SEC-CLI-97).
#[tauri::command]
pub(crate) async fn push_test(
    app: AppHandle,
    webview: tauri::Webview,
    nonce: Option<String>,
) -> Result<serde_json::Value, String> {
    let host = host(&app)?;
    if !moqui_client_tauri::ShellHost::is_shell_page(host.as_ref(), &webview, nonce.as_deref()) {
        return Err("Not the shell's page".to_string());
    }
    let account = host.signed_in().ok_or("No account is signed in")?;
    // its post is reqwest's blocking client: on Tauri's blocking pool, never a runtime worker
    moqui_client_tauri::commands::blocking(move || {
        let state = moqui_client_tauri::state(&app)?;
        crate::native::test_push(&state.core, &account)
    })
    .await
}

/// The native code's part of the check (`PushCheck.state`), or none on the desktop.
fn native_state() -> Result<serde_json::Value, String> {
    #[cfg(target_os = "android")]
    {
        let text = crate::android::push_check_state()?;
        serde_json::from_str(&text).map_err(|err| err.to_string())
    }
    #[cfg(not(target_os = "android"))]
    Ok(serde_json::json!({}))
}

/// What the shell says of a call to the native code (MT2): `joined` (its media is up), `left` (left, ended, or never
/// joined), `screen` and `offScreen` (its call screen shown or left: over the lock screen the app shows the call's
/// screen only), `held` (call waiting put it on hold: its leg stays in the call, and its Telecom call goes on hold;
/// `joined` again takes it off), and `video` or `voice` (the call's kind now: its default audio route, and
/// picture-in-picture for video; plans/archive/Comms-Messaging.md §8.3 items 3 to 5).
pub(crate) const CALL_STATES: [&str; 7] = ["joined", "left", "screen", "offScreen", "held", "video", "voice"];

/// The call's audio for the shell's speaker button (plans/archive/Comms-Messaging.md §8.3 item 5): `{route, routes}`, the
/// route in use and the ones Telecom offers (`earpiece`, `speaker`, `wired`, `bluetooth`). The shell's only.
#[tauri::command(async)]
pub(crate) fn call_audio(
    app: AppHandle,
    webview: tauri::Webview,
    nonce: Option<String>,
) -> Result<serde_json::Value, String> {
    let host = host(&app)?;
    if !moqui_client_tauri::ShellHost::is_shell_page(host.as_ref(), &webview, nonce.as_deref()) {
        return Err("Not the shell's page".to_string());
    }
    #[cfg(target_os = "android")]
    {
        let text = crate::android::call_audio_state()?;
        serde_json::from_str(&text).map_err(|err| err.to_string())
    }
    #[cfg(not(target_os = "android"))]
    Ok(serde_json::json!({ "route": null, "routes": [] }))
}

/// Screen security for `reason` (`ScreenSecurity.set`, Android's `FLAG_SECURE`; plans/archive/Comms-Messaging.md §18.3 phase 16):
/// whether it is on now. Elsewhere nothing is done and the answer is false. Only for the shell's page.
#[tauri::command(async)]
pub(crate) fn secure_screen(
    app: AppHandle,
    webview: tauri::Webview,
    nonce: Option<String>,
    reason: String,
    on: bool,
) -> Result<bool, String> {
    let host = host(&app)?;
    if !moqui_client_tauri::ShellHost::is_shell_page(host.as_ref(), &webview, nonce.as_deref()) {
        return Err("Not the shell's page".to_string());
    }
    let reason: String = reason
        .chars()
        .filter(|c| c.is_ascii_alphanumeric() || ":-_".contains(*c))
        .take(64)
        .collect();
    if reason.is_empty() {
        return Err("No reason".to_string());
    }
    #[cfg(target_os = "android")]
    return crate::android::secure_screen(&reason, on);
    #[cfg(not(target_os = "android"))]
    {
        log::info!("Screen security for {reason}: {on}");
        Ok(false)
    }
}

/// An event the shell asks the phone's calendar app to add (plans/archive/Comms-Messaging.md §18.3 phase 19).
#[derive(serde::Deserialize, Debug, Default)]
#[serde(rename_all = "camelCase", default)]
pub(crate) struct CalendarEntry {
    title: String,
    start: i64,
    end: i64,
    all_day: bool,
    time_zone: String,
    place: String,
    description: String,
}

/// The phone's calendar app opened on a new event filled in from `entry` (`CalendarIntent.insert`, Android's
/// `ACTION_INSERT`: the calendar app saves it, so the app needs no calendar permission). Whether it opened; false
/// elsewhere and when no calendar app takes it, so the page offers the .ics file. Only for the shell's page.
#[tauri::command(async)]
pub(crate) fn calendar_insert(
    app: AppHandle,
    webview: tauri::Webview,
    nonce: Option<String>,
    entry: CalendarEntry,
) -> Result<bool, String> {
    let host = host(&app)?;
    if !moqui_client_tauri::ShellHost::is_shell_page(host.as_ref(), &webview, nonce.as_deref()) {
        return Err("Not the shell's page".to_string());
    }
    let title = clip(&entry.title, 200);
    if title.is_empty() || entry.start <= 0 || entry.end <= entry.start {
        return Err("An event needs its title, start and end".to_string());
    }
    let zone: String = entry
        .time_zone
        .chars()
        .filter(|c| c.is_ascii_alphanumeric() || "/_+-".contains(*c))
        .take(64)
        .collect();
    let place = clip(&entry.place, 300);
    let description = clip_lines(&entry.description, 2000);
    #[cfg(target_os = "android")]
    return crate::android::calendar_insert(
        &title,
        entry.start,
        entry.end,
        entry.all_day,
        &zone,
        &place,
        &description,
    );
    #[cfg(not(target_os = "android"))]
    {
        log::info!(
            "Calendar entry {title} at {} for {} ({zone}, {place}, {} characters)",
            entry.start,
            entry.all_day,
            description.len()
        );
        Ok(false)
    }
}

/// `text` with its line breaks kept and other control characters dropped, trimmed, at most `max` characters.
pub(crate) fn clip_lines(text: &str, max: usize) -> String {
    let cleaned: String = text.chars().filter(|c| *c == '\n' || !c.is_control()).collect();
    cleaned
        .trim()
        .chars()
        .take(max)
        .collect::<String>()
        .trim_end()
        .to_string()
}

/// The routes the shell's speaker button may choose.
pub(crate) const AUDIO_ROUTES: [&str; 4] = ["earpiece", "speaker", "wired", "bluetooth"];

/// The shell's speaker button: the call's audio to `route` ([`AUDIO_ROUTES`]) for the rest of the call. Whether
/// Telecom was asked (false: no call in Telecom, or no such route now).
#[tauri::command(async)]
pub(crate) fn call_audio_route(
    app: AppHandle,
    webview: tauri::Webview,
    nonce: Option<String>,
    route: String,
) -> Result<bool, String> {
    let host = host(&app)?;
    if !moqui_client_tauri::ShellHost::is_shell_page(host.as_ref(), &webview, nonce.as_deref()) {
        return Err("Not the shell's page".to_string());
    }
    let route = AUDIO_ROUTES
        .iter()
        .find(|known| **known == route)
        .ok_or("Not an audio route")?;
    #[cfg(target_os = "android")]
    return crate::android::call_audio_route(route);
    #[cfg(not(target_os = "android"))]
    {
        log::info!("The call's audio to {route}");
        Ok(false)
    }
}

/// The shell's call `callSessionId` is in `state` ([`CALL_STATES`]): the native call (the Telecom call, the foreground
/// service, the showing over the lock screen) is kept while the page has the call and ended after. The shell's only
/// (it owns the calls); the native code acts only on a call it answered. `leg` (with `joined`) is the page's leg in it,
/// which the host leaves when the page's renderer goes.
#[tauri::command(async)]
pub(crate) fn call_state(
    app: AppHandle,
    webview: tauri::Webview,
    nonce: Option<String>,
    call_session_id: String,
    state: String,
    name: Option<String>,
    leg: Option<String>,
) -> Result<(), String> {
    let host = host(&app)?;
    // the check and the telling under one lock with the page's end, so a joined of a page going is told before its end
    let _calls = moqui_lib::sync::lock(&host.calls);
    if !moqui_client_tauri::ShellHost::is_shell_page(host.as_ref(), &webview, nonce.as_deref()) {
        return Err("Not the shell's page".to_string());
    }
    let id = crate::calls::call_id(&call_session_id).ok_or("Not a call id")?;
    let state = CALL_STATES
        .iter()
        .find(|known| **known == state)
        .ok_or("Not a call state")?;
    // the call's name for a car or a watch (with joined): the room, or the other people
    let name = call_name(name.as_deref());
    let account = host.signed_in();
    moqui_lib::sync::lock(&host.legs).said(id, state, leg.as_deref(), account);
    #[cfg(target_os = "android")]
    crate::android::page_call_state(id, state, &name)?;
    #[cfg(not(target_os = "android"))]
    log::info!("The call {id} is {state} {name}");
    Ok(())
}

/// The shell's call `callSessionId`'s microphone (plans/archive/Autofill-Tools.md §3.9, AT7): the call's notification shows
/// Mute or Unmute by it ([`call_notice`]). The shell's only.
#[tauri::command(async)]
pub(crate) fn call_status(
    app: AppHandle,
    webview: tauri::Webview,
    nonce: Option<String>,
    call_session_id: String,
    muted: bool,
    push_to_talk: bool,
    talking: bool,
) -> Result<(), String> {
    let host = host(&app)?;
    if !moqui_client_tauri::ShellHost::is_shell_page(host.as_ref(), &webview, nonce.as_deref()) {
        return Err("Not the shell's page".to_string());
    }
    let id = crate::calls::call_id(&call_session_id).ok_or("Not a call id")?;
    let notice = call_notice(muted, push_to_talk, talking);
    #[cfg(target_os = "android")]
    crate::android::page_call_mute(id, notice)?;
    #[cfg(not(target_os = "android"))]
    log::info!("The call {id}'s notification: {notice}");
    Ok(())
}

/// What the call's notification offers for the microphone: `unmute` while it is muted, `mute` while it is on, `none`
/// with push-to-talk (a notification's button cannot be held; the call's screen has Hold to talk).
pub(crate) fn call_notice(muted: bool, push_to_talk: bool, _talking: bool) -> &'static str {
    match (push_to_talk, muted) {
        (true, _) => "none",
        (false, true) => "unmute",
        (false, false) => "mute",
    }
}

/// A call's name as a car or a watch shows it: one line, at most 80 characters, no control characters.
pub(crate) fn call_name(name: Option<&str>) -> String {
    clip(name.unwrap_or(""), 80).trim().to_string()
}

/// Whether the shell's call screen of `callSessionId` answers it by itself: only once, for the call the user answered
/// on the phone's call screen (the host hands it over), never for a link of a page's.
#[tauri::command(async)]
pub(crate) fn call_take_answer(
    app: AppHandle,
    webview: tauri::Webview,
    nonce: Option<String>,
    call_session_id: String,
) -> Result<bool, String> {
    let host = host(&app)?;
    if !moqui_client_tauri::ShellHost::is_shell_page(host.as_ref(), &webview, nonce.as_deref()) {
        return Err("Not the shell's page".to_string());
    }
    Ok(host.take_answer(&call_session_id))
}

/// The shell's word, as it loads for the current account, of whether it has a number to call from (its Dialer's caller
/// IDs, plans/archive/Comms-Messaging.md §9.1): the app's calling account for the phone's dialer is registered while an account
/// here has one, and taken away when none has. The shell's only.
#[tauri::command(async)]
pub(crate) fn call_dial_account(
    app: AppHandle,
    webview: tauri::Webview,
    nonce: Option<String>,
    can_call: bool,
) -> Result<(), String> {
    let host = host(&app)?;
    if !moqui_client_tauri::ShellHost::is_shell_page(host.as_ref(), &webview, nonce.as_deref()) {
        return Err("Not the shell's page".to_string());
    }
    let account = host.signed_in().ok_or("No account is signed in")?;
    host.set_dial_account(&account, can_call)
}

/// The number from the phone's dialer waiting for the user's pick of the account that calls it (the current account
/// cannot, several others can): `{number, accounts: [{id, label}]}`, or null. For the Dialer of the account it was
/// shown on, within two minutes.
#[tauri::command(async)]
pub(crate) fn call_dial_choice(
    app: AppHandle,
    webview: tauri::Webview,
    nonce: Option<String>,
) -> Result<serde_json::Value, String> {
    let host = host(&app)?;
    if !moqui_client_tauri::ShellHost::is_shell_page(host.as_ref(), &webview, nonce.as_deref()) {
        return Err("Not the shell's page".to_string());
    }
    Ok(match host.dial_choice() {
        Some((number, accounts)) => serde_json::json!({
            "number": number,
            "accounts": accounts.into_iter().map(|(id, label)| serde_json::json!({"id": id, "label": label})).collect::<Vec<_>>(),
        }),
        None => serde_json::Value::Null,
    })
}

/// The user's pick of `account` for the number waiting (`call_dial_choice`): that account's Dialer with the number
/// filled in, the account made current. The user still presses Call.
#[tauri::command(async)]
pub(crate) fn call_dial_from(
    app: AppHandle,
    webview: tauri::Webview,
    nonce: Option<String>,
    account: String,
) -> Result<(), String> {
    let host = host(&app)?;
    if !moqui_client_tauri::ShellHost::is_shell_page(host.as_ref(), &webview, nonce.as_deref()) {
        return Err("Not the shell's page".to_string());
    }
    host.dial_from(&account)
}

/// The most contacts a search gives.
#[cfg_attr(not(target_os = "android"), allow(dead_code))]
const CONTACTS_MAX: i32 = 10;
/// The most numbers named at once.
const NAMES_MAX: usize = 50;

/// The phone's contacts whose name or number has `term` (plans/archive/Comms-Messaging.md §9.2), for the new-chat picker:
/// `[{name, number}]`, at most ten. The first search asks for the contacts permission (with its reason); without it,
/// none. Read on the phone only, for the shell's page; nothing is sent anywhere. The permission's answer is waited for on
/// Tauri's blocking pool, never a runtime worker.
#[tauri::command]
pub(crate) async fn contacts_search(
    app: AppHandle,
    webview: tauri::Webview,
    nonce: Option<String>,
    term: String,
) -> Result<serde_json::Value, String> {
    let host = host(&app)?;
    if !moqui_client_tauri::ShellHost::is_shell_page(host.as_ref(), &webview, nonce.as_deref()) {
        return Err("Not the shell's page".to_string());
    }
    let Some(term) = contact_term(&term) else {
        return Ok(serde_json::json!([]));
    };
    moqui_client_tauri::commands::blocking(move || {
        #[cfg(target_os = "android")]
        {
            let text = crate::android::contacts_search(&term, CONTACTS_MAX)?;
            serde_json::from_str(&text).map_err(|err| err.to_string())
        }
        #[cfg(not(target_os = "android"))]
        {
            log::info!(
                "No phone contacts here to search for {} characters",
                term.chars().count()
            );
            Ok(serde_json::json!([]))
        }
    })
    .await
}

/// The names the phone's contacts have for `numbers` (E.164, at most 50; others are left out): `{number: name}`. Never
/// asks for the permission (a room list is not a use); without it, none. The shell's page only; nothing is sent.
#[tauri::command(async)]
pub(crate) fn contact_names(
    app: AppHandle,
    webview: tauri::Webview,
    nonce: Option<String>,
    numbers: Vec<String>,
) -> Result<serde_json::Value, String> {
    let host = host(&app)?;
    if !moqui_client_tauri::ShellHost::is_shell_page(host.as_ref(), &webview, nonce.as_deref()) {
        return Err("Not the shell's page".to_string());
    }
    let numbers = contact_numbers(&numbers);
    if numbers.is_empty() {
        return Ok(serde_json::json!({}));
    }
    #[cfg(target_os = "android")]
    {
        let text = crate::android::contact_names(&numbers)?;
        serde_json::from_str(&text).map_err(|err| err.to_string())
    }
    #[cfg(not(target_os = "android"))]
    {
        log::info!("No phone contacts here to name {} numbers", numbers.len());
        Ok(serde_json::json!({}))
    }
}

/// The thumbnails the phone's contacts have for `numbers` (E.164, at most 50; others are left out): `{number: data
/// URL}`, for the avatars of phone rooms (plans/archive/Comms-Messaging2.md §4). Never asks for the permission; without it,
/// none. The shell's page only; nothing is sent.
#[tauri::command(async)]
pub(crate) fn contact_photos(
    app: AppHandle,
    webview: tauri::Webview,
    nonce: Option<String>,
    numbers: Vec<String>,
) -> Result<serde_json::Value, String> {
    let host = host(&app)?;
    if !moqui_client_tauri::ShellHost::is_shell_page(host.as_ref(), &webview, nonce.as_deref()) {
        return Err("Not the shell's page".to_string());
    }
    let numbers = contact_numbers(&numbers);
    if numbers.is_empty() {
        return Ok(serde_json::json!({}));
    }
    #[cfg(target_os = "android")]
    {
        let text = crate::android::contact_photos(&numbers)?;
        serde_json::from_str(&text).map_err(|err| err.to_string())
    }
    #[cfg(not(target_os = "android"))]
    {
        log::info!("No phone contacts here to show {} numbers", numbers.len());
        Ok(serde_json::json!({}))
    }
}

/// The contacts sync of the current account (plans/archive/Comms-Messaging2.md §4), for the shell's phone check: `{available,
/// on, lastSync, error, message}` (`crate::contacts::state_of`), and with `offer`, `offer` true once after a sign-in
/// where the sync can be turned on and is not (the shell's one-time offer). The shell's page only.
#[tauri::command(async)]
pub(crate) fn contacts_sync_state(
    app: AppHandle,
    webview: tauri::Webview,
    nonce: Option<String>,
    offer: Option<bool>,
) -> Result<serde_json::Value, String> {
    let host = host(&app)?;
    if !moqui_client_tauri::ShellHost::is_shell_page(host.as_ref(), &webview, nonce.as_deref()) {
        return Err("Not the shell's page".to_string());
    }
    let account = host.signed_in().ok_or("No account is signed in")?;
    let state = moqui_client_tauri::state(&app)?;
    let mut answer = contacts_state(&state.core, &account);
    if offer == Some(true) {
        answer["offer"] = crate::contacts::offer(host.client_dir(), &account, &answer).into();
    }
    Ok(answer)
}

/// The sync's state of `account` ([`contacts_sync_state`], and the phone check's `contactsSync`).
fn contacts_state(core: &moqui_client::app::Client, account: &str) -> serde_json::Value {
    let available = core.server_sync_of(account).contacts_url.is_some();
    let kept = moqui_client::carddav::Credentials::load(core.keys(), account).is_some();
    crate::contacts::state_of(available, kept, &crate::contacts::native_state(account))
}

/// Turn the contacts sync on for the current account (plans/archive/Comms-Messaging2.md §4), after the page ran
/// `moqui.reauth.ensure()`: `{state}` of `crate::contacts::Enabled` (`unavailable` without the server's contact books,
/// `permissionDenied`, `reauthRequired`, for which the page runs `moqui.reauth.confirm()` and asks once more,
/// `refused`, `on`). The contacts permissions are asked here, after the app's dialog that says why. The shell's page
/// only. Waits for the person's answer and makes a request, so on Tauri's blocking pool.
#[tauri::command]
pub(crate) async fn contacts_sync_enable(
    app: AppHandle,
    webview: tauri::Webview,
    nonce: Option<String>,
) -> Result<serde_json::Value, String> {
    let host = host(&app)?;
    if !moqui_client_tauri::ShellHost::is_shell_page(host.as_ref(), &webview, nonce.as_deref()) {
        return Err("Not the shell's page".to_string());
    }
    let account = host.signed_in().ok_or("No account is signed in")?;
    let dir = host.client_dir().to_path_buf();
    moqui_client_tauri::commands::blocking(move || {
        let state = moqui_client_tauri::state(&app)?;
        let core = &state.core;
        let contacts_url = core.server_sync_of(&account).contacts_url;
        let asked = crate::native::asked(core)
            .into_iter()
            .find(|asked| asked.account.id == account)
            .ok_or_else(|| format!("the account {account} is not signed in here"))?;
        let period = crate::contacts::period(crate::native::push_registered(&dir, &account));
        let enabled = crate::contacts::enable(
            contacts_url.as_deref(),
            core.keys(),
            &asked,
            period,
            &crate::contacts::AndroidPhone,
            &crate::native::ProxyPoster(core),
        )?;
        Ok(enabled.to_json())
    })
    .await
}

/// Turn the contacts sync off for the current account: its password revoked on the server, its key store entry deleted
/// and the Android account removed with the contacts it synced (they stay on the server). `{state: off}`. The shell's
/// page only; on Tauri's blocking pool (a request).
#[tauri::command]
pub(crate) async fn contacts_sync_disable(
    app: AppHandle,
    webview: tauri::Webview,
    nonce: Option<String>,
) -> Result<serde_json::Value, String> {
    let host = host(&app)?;
    if !moqui_client_tauri::ShellHost::is_shell_page(host.as_ref(), &webview, nonce.as_deref()) {
        return Err("Not the shell's page".to_string());
    }
    let account = host.signed_in().ok_or("No account is signed in")?;
    moqui_client_tauri::commands::blocking(move || {
        let state = moqui_client_tauri::state(&app)?;
        let core = &state.core;
        let asked = crate::native::asked(core)
            .into_iter()
            .find(|asked| asked.account.id == account);
        crate::contacts::disable(
            core.keys(),
            &account,
            asked.as_ref(),
            &crate::contacts::AndroidPhone,
            &crate::native::ProxyPoster(core),
        );
        Ok(serde_json::json!({"state": "off"}))
    })
    .await
}

/// A contacts search's term: trimmed, no control characters, two to 100 characters; none otherwise.
pub(crate) fn contact_term(term: &str) -> Option<String> {
    let term = clip(term, 100);
    (term.chars().count() >= 2).then_some(term)
}

/// The numbers a page asks names of that are E.164 (`+` and 5 to 15 digits), once each, at most [`NAMES_MAX`].
pub(crate) fn contact_numbers(numbers: &[String]) -> Vec<String> {
    let mut out: Vec<String> = Vec::new();
    for number in numbers.iter().map(|number| number.trim()) {
        let digits = number.strip_prefix('+').unwrap_or("");
        let e164 = (5..=15).contains(&digits.len()) && digits.chars().all(|c| c.is_ascii_digit());
        if e164 && !out.iter().any(|kept| kept == number) {
            out.push(number.to_string());
        }
        if out.len() >= NAMES_MAX {
            break;
        }
    }
    out
}

/// The most of a link that the question before it opens shows.
const LINK_SHOWN: usize = 300;

/// Open `url` outside the app: http and https on the web, mailto, tel, sip and geo, or another app's own scheme, which
/// follows a tap of the person's or is asked about ([`may_open`]). An error when the person says no or no app on the phone
/// opens it, so the page can offer another way. On Tauri's blocking pool, as the question waits for its answer.
#[tauri::command]
pub(crate) async fn open_external(url: String) -> Result<(), String> {
    let url = external_url(&url)?;
    let now = std::time::Instant::now();
    moqui_client_tauri::commands::blocking(move || {
        let server = crate::native::host()
            .and_then(|host| host.page.app_server())
            .unwrap_or_default();
        let ask = |page| ask_link(&clip(url.as_str(), LINK_SHOWN), &server, page);
        if !may_open(crate::download_ask::gate(), &url, now, &server, ask) {
            return Err("The link to another app was not opened".to_string());
        }
        crate::try_open_externally(&url)
    })
    .await
}

/// Whether `url`, which a page of `server` gives, may open: the web, mail, phone, call and map links always, another app's
/// own scheme once for a tap of the person's shortly before `now`, which the native code says (`gate`), else by the answer
/// to `ask`, as a download ([`crate::download_ask::Gate::allows`]).
pub(crate) fn may_open(
    gate: &crate::download_ask::Gate,
    url: &Url,
    now: std::time::Instant,
    server: &str,
    ask: impl FnOnce(u64) -> crate::download_ask::Answer,
) -> bool {
    !app_scheme(url.scheme()) || gate.allows(crate::download_ask::Act::Link, gate.began(now), server, ask)
}

/// Ask the person whether `link`, of a page of `server`, opens in another app, in the app's own dialog.
fn ask_link(link: &str, server: &str, page: u64) -> crate::download_ask::Answer {
    #[cfg(target_os = "android")]
    return crate::android::link_ask(link, server, page)
        .inspect_err(|err| log::error!("The question before a link did not show: {err}"))
        .unwrap_or(crate::download_ask::Answer::NotAsked);
    #[cfg(not(target_os = "android"))]
    {
        let _ = (link, server, page);
        crate::download_ask::Answer::NotAsked
    }
}

/// Share plain text and/or a URL through Android's native share sheet (excluding this app).
#[tauri::command(async)]
pub(crate) fn share_text(title: Option<String>, text: Option<String>, url: Option<String>) -> Result<(), String> {
    let title = title.unwrap_or_default();
    let text = text.unwrap_or_default();
    let url = url.unwrap_or_default();
    if title.trim().is_empty() && text.trim().is_empty() && url.trim().is_empty() {
        return Err("Nothing to share".to_string());
    }
    #[cfg(target_os = "android")]
    {
        crate::android::share_text(&title, &text, &url)
    }
    #[cfg(not(target_os = "android"))]
    {
        let _ = (title, text, url);
        Ok(())
    }
}

/// Open the system "Open by default" link settings for this app on Android.
#[tauri::command(async)]
pub(crate) fn open_link_settings() -> Result<(), String> {
    #[cfg(target_os = "android")]
    {
        crate::android::open_link_settings()
    }
    #[cfg(not(target_os = "android"))]
    {
        Ok(())
    }
}

/// The schemes never opened outside the app, though a phone app may say it handles them: the phone's files and data,
/// scripts, intents and pages of the WebView.
const SCHEMES_KEPT: [&str; 14] = [
    "file",
    "content",
    "intent",
    "javascript",
    "data",
    "blob",
    "about",
    "android-app",
    "jar",
    "view-source",
    "chrome",
    "ws",
    "wss",
    "ftp",
];

/// `text` as a URL the system may open: http and https with a host that is not the app's, mailto, tel, sip and geo,
/// or another app's own scheme (letters, digits, `+` and `-`, as `notes-app:`). A scheme with a dot is an app's
/// reverse-domain link, as this app's own sign-in return, so it is not opened.
pub(crate) fn external_url(text: &str) -> Result<Url, String> {
    if text.len() > URL_MAX {
        return Err("The URL is too long".to_string());
    }
    let url = Url::parse(text.trim()).map_err(|err| format!("Not a URL: {err}"))?;
    match url.scheme() {
        "http" | "https" => match url.host_str() {
            None | Some("") => Err("The URL has no host".to_string()),
            Some(host) if crate::host::own_host(host) => {
                Err("The URL is the app's own; open it in the app".to_string())
            }
            Some(_) => Ok(url),
        },
        // geo: a chat location's Open in maps, for the phone's maps app (plans/archive/Comms-Messaging.md §18.3 phase 20)
        "mailto" | "tel" | "sip" | "geo" => Ok(url),
        scheme if app_scheme(scheme) => Ok(url),
        scheme => Err(format!("Not opened outside the app: {scheme}:")),
    }
}

/// The links any phone has an app for, which open with no tap.
const SCHEMES_OPEN: [&str; 6] = ["http", "https", "mailto", "tel", "sip", "geo"];

/// Another app's own scheme: a short name of letters, digits, `+` and `-`, not one of SCHEMES_KEPT or
/// SCHEMES_OPEN.
fn app_scheme(scheme: &str) -> bool {
    (2..=32).contains(&scheme.len())
        && scheme.starts_with(|c: char| c.is_ascii_lowercase())
        && scheme
            .chars()
            .all(|c| c.is_ascii_lowercase() || c.is_ascii_digit() || c == '+' || c == '-')
        && !SCHEMES_KEPT.contains(&scheme)
        && !SCHEMES_OPEN.contains(&scheme)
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

/// A server page's request to the web (`moquiDesktop.webRequest`): see the module's text. The main webview's server
/// pages only (`moqui-app`), not the shell and not a frame (the host takes no IPC from frames), and the current
/// account's page only: the hosts are those its server publishes (`ServerSync::web_hosts`), and an answer that comes
/// after the page's account changed is dropped.
/// The request is blocking (reqwest's blocking client has its own runtime), so it runs on a blocking thread: in an
/// async worker that runtime would panic when it is dropped.
#[tauri::command]
pub(crate) async fn web_request(
    app: AppHandle,
    webview: tauri::Webview,
    method: Option<String>,
    url: String,
    headers: Option<Vec<(String, String)>>,
    body: Option<String>,
) -> Result<crate::web::WebAnswer, String> {
    let page = webview.url().map_err(|err| err.to_string())?;
    if webview.label() != crate::host::MAIN || page.origin().ascii_serialization() != moqui_client_tauri::APP_ORIGIN {
        return Err("Not a server page".to_string());
    }
    let account = page_account(&app, &webview)?;
    let (asking, handle) = (account.clone(), app.clone());
    let answer = tauri::async_runtime::spawn_blocking(move || {
        let hosts = moqui_client_tauri::state(&handle)?
            .core
            .server_sync_of(&asking)
            .web_hosts;
        crate::web::request(
            method.as_deref().unwrap_or("GET"),
            &url,
            &headers.unwrap_or_default(),
            body.as_deref(),
            &hosts,
        )
    })
    .await
    .map_err(|err| format!("The web request stopped: {err}"))??;
    // the page went on to another account (a switch, a sign-out) while the request ran: not its answer
    if page_account(&app, &webview).ok().as_deref() != Some(account.as_str()) {
        return Err("The page's account changed".to_string());
    }
    Ok(answer)
}

/// A server page's media in the background (`moquiDesktop.media`, src/media.rs): `start`, `update` or `stop` the
/// media notification and its foreground service. The main webview's server pages only (`moqui-app`), not the shell
/// and not a frame.
#[tauri::command(async)]
pub(crate) fn media_session(
    webview: tauri::Webview,
    action: String,
    info: Option<crate::media::MediaInfo>,
) -> Result<(), String> {
    let page = webview.url().map_err(|err| err.to_string())?;
    if webview.label() != crate::host::MAIN || page.origin().ascii_serialization() != moqui_client_tauri::APP_ORIGIN {
        return Err("Not a server page".to_string());
    }
    let action = crate::media::action(&action)?;
    let state = crate::media::state(&info.unwrap_or_default());
    let json = serde_json::to_string(&state).map_err(|err| err.to_string())?;
    #[cfg(target_os = "android")]
    crate::android::media_session(action, &json)?;
    #[cfg(not(target_os = "android"))]
    log::debug!("Media {action}: {json} (no media notification here)");
    static ASKED: std::sync::Mutex<Option<String>> = std::sync::Mutex::new(None);
    let path = crate::media::artwork_to_ask(&mut moqui_lib::sync::lock(&ASKED), action, &state);
    if let Some(path) = path {
        let app = webview.app_handle().clone();
        let account = moqui_client_tauri::state(&app)?.account_of(crate::host::MAIN);
        let Some((account, key)) = account else {
            return Err("No account is signed in".to_string());
        };
        moqui_client_tauri::scheme::run(Box::new(move || show_artwork(&app, &account, key.as_deref(), &path)));
    }
    Ok(())
}

/// The picture at `path` of `account`'s server, for the media notification that is shown already: not once the page went on to
/// another account, whose media may have the same path.
fn show_artwork(app: &AppHandle, account: &moqui_client::account::Account, key: Option<&str>, path: &str) {
    let fetched = moqui_client_tauri::state(app).and_then(|state| {
        let wait = crate::media::ARTWORK_WAIT;
        let bytes = crate::media::fetch_artwork(state.core.proxy(), &account.server, key, path, wait)?;
        let page = state.account_of(crate::host::MAIN);
        if page.is_none_or(|(now, _)| now.id != account.id) {
            return Err("the page's account changed".to_string());
        }
        Ok(bytes)
    });
    #[cfg(target_os = "android")]
    let fetched = fetched.and_then(|bytes| crate::android::media_artwork(path, &bytes));
    // without the path, which names what plays, in the phone's log
    if let Err(err) = fetched {
        log::info!("Media: no artwork: {err}");
    }
}

/// The orientation of the page's next fullscreen (`moquiDesktop.fullscreenOrientation`): `portrait`, `landscape` (the
/// default) or `auto` (the orientation before). The page asks before it calls requestFullscreen; the fullscreen view
/// takes it as it shows, or at once when one shows. It holds until the fullscreen ends. The main webview only, not a
/// frame.
#[tauri::command(async)]
pub(crate) fn fullscreen_orientation(webview: tauri::Webview, orientation: String) -> Result<(), String> {
    if webview.label() != crate::host::MAIN {
        return Err("Not the app's page".to_string());
    }
    let orientation = orientation_of(&orientation)?;
    #[cfg(target_os = "android")]
    return crate::android::fullscreen_orientation(orientation);
    #[cfg(not(target_os = "android"))]
    {
        log::debug!("Fullscreen orientation {orientation} (no orientation here)");
        Ok(())
    }
}

/// The web links opened with the app that the page has not opened yet (src/links.rs, `moquiDesktop.links`), oldest
/// first, once the ones in `done` (the page opened them) are gone. A server page in the main webview only.
#[tauri::command(async)]
pub(crate) fn opened_links(webview: tauri::Webview, done: Option<Vec<String>>) -> Result<Vec<String>, String> {
    let page = webview.url().map_err(|err| err.to_string())?;
    if webview.label() != crate::host::MAIN || page.origin().ascii_serialization() != moqui_client_tauri::APP_ORIGIN {
        return Err("Not a server page".to_string());
    }
    Ok(crate::links::kept(&done.unwrap_or_default()))
}

/// The person's pick in the shell's Share to for a share's files (src/share.rs, `moquiDesktop.shareSend`): `files`
/// (the user's Files), `note` (today's note in Knowledge, its images) or `drop` (Cancel). The files go from the host
/// with the current account's key, never through the page. Only for the shell's page.
#[tauri::command]
pub(crate) async fn share_send(
    app: AppHandle,
    webview: tauri::Webview,
    nonce: Option<String>,
    id: u64,
    to: String,
) -> Result<serde_json::Value, String> {
    let host = host(&app)?;
    if !moqui_client_tauri::ShellHost::is_shell_page(host.as_ref(), &webview, nonce.as_deref()) {
        return Err("Not the shell's page".to_string());
    }
    // its posts are reqwest's blocking client: on Tauri's blocking pool, never a runtime worker (there it panicked,
    // "Cannot drop a runtime in a context where blocking is not allowed", and the shell's Sending never answered)
    moqui_client_tauri::commands::blocking(move || {
        let state = moqui_client_tauri::state(&app)?;
        crate::share::send(&state.core, id, &to)
    })
    .await
}

/// A sign-in to a known site in the app's own screen (src/signin.rs, `moquiDesktop.siteSignIn`): the site's session
/// cookie once the user signed in, none when they left the screen. The screen first says, in the app's own words, that
/// the account's server gets the session. A server page in the main webview only; the answer goes to it only if it is
/// still a server page of the same account.
#[tauri::command(async)]
pub(crate) fn site_sign_in(
    app: AppHandle,
    webview: tauri::Webview,
    site: String,
) -> Result<Option<crate::signin::SignedIn>, String> {
    let page = webview.url().map_err(|err| err.to_string())?;
    if webview.label() != crate::host::MAIN || page.origin().ascii_serialization() != moqui_client_tauri::APP_ORIGIN {
        return Err("Not a server page".to_string());
    }
    let site = crate::signin::site(&site)?;
    let account = page_account(&app, &webview)?;
    let server = moqui_client_tauri::state(&app)?
        .core
        .account(&account)
        .and_then(|(account, _)| crate::join::server_host(&account))
        .ok_or("The account is not signed in here")?;
    #[cfg(target_os = "android")]
    {
        let rx = crate::signin::begin(site);
        crate::android::site_sign_in(site, &server)?;
        let answer = crate::signin::wait(&rx, crate::signin::WAIT);
        let still = webview.url().ok().map(|url| url.origin().ascii_serialization());
        if still.as_deref() != Some(moqui_client_tauri::APP_ORIGIN)
            || page_account(&app, &webview).ok().as_deref() != Some(account.as_str())
        {
            return Err("The page changed during the sign-in".to_string());
        }
        Ok(answer)
    }
    #[cfg(not(target_os = "android"))]
    {
        let _ = (site, account, server);
        Err("No sign-in screen here".to_string())
    }
}

/// A fullscreen orientation the page may ask for, or an error.
pub(crate) fn orientation_of(given: &str) -> Result<&'static str, String> {
    match given.trim() {
        "portrait" => Ok("portrait"),
        "landscape" => Ok("landscape"),
        "auto" => Ok("auto"),
        other => Err(format!("Not a fullscreen orientation: {}", clip(other, 20))),
    }
}

/// The shell's page, or an error: the screen share is the call's, which the shell owns.
fn require_shell(app: &AppHandle, webview: &tauri::Webview, nonce: Option<&str>) -> Result<(), String> {
    let host = host(app)?;
    if !moqui_client_tauri::ShellHost::is_shell_page(host.as_ref(), webview, nonce) {
        return Err("Not the shell's page".to_string());
    }
    Ok(())
}

/// The native screen share (plans/archive/MM-Spike.md): ask the system's consent to capture the screen; once given the
/// capture starts and its frames go to the leg the page connects (`screen_offer`). Whether the consent was asked.
#[tauri::command(async)]
pub(crate) fn screen_start(app: AppHandle, webview: tauri::Webview, nonce: Option<String>) -> Result<bool, String> {
    require_shell(&app, &webview, nonce.as_deref())?;
    #[cfg(target_os = "android")]
    return crate::android::screen_request();
    #[cfg(not(target_os = "android"))]
    Err("No screen capture here".to_string())
}

/// The screen leg's offer, for the page's `join` frame of the leg `add#ScreenLeg` made; `encrypted` for an end-to-end
/// encrypted call, whose leg sends nothing before its key (`screen_key`).
#[tauri::command(async)]
pub(crate) fn screen_offer(
    app: AppHandle,
    webview: tauri::Webview,
    nonce: Option<String>,
    encrypted: Option<bool>,
) -> Result<String, String> {
    require_shell(&app, &webview, nonce.as_deref())?;
    crate::screen::offer(encrypted == Some(true))
}

/// The screen leg's SFrame key in an end-to-end encrypted call: its KID and base key (base64), from the page's call
/// keys, used after `useAfterMs` (none for the first). The shell's page only: the key is its own leg's sender key.
#[tauri::command(async)]
pub(crate) fn screen_key(
    app: AppHandle,
    webview: tauri::Webview,
    nonce: Option<String>,
    kid: u64,
    key: String,
    use_after_ms: Option<u64>,
) -> Result<(), String> {
    require_shell(&app, &webview, nonce.as_deref())?;
    use base64::Engine as _;
    let base = base64::engine::general_purpose::STANDARD
        .decode(key.trim())
        .map_err(|_| "Not a key".to_string())?;
    crate::screen::set_key(
        kid,
        base,
        std::time::Duration::from_millis(use_after_ms.unwrap_or(0).min(10_000)),
    )
}

/// The media server's answer to the screen leg's offer (its `joined` frame).
#[tauri::command(async)]
pub(crate) fn screen_answer(
    app: AppHandle,
    webview: tauri::Webview,
    nonce: Option<String>,
    sdp: String,
) -> Result<(), String> {
    require_shell(&app, &webview, nonce.as_deref())?;
    crate::screen::answer(sdp)
}

/// An offer of the media server's to the screen leg: the answer the page sends back.
#[tauri::command(async)]
pub(crate) fn screen_remote_offer(
    app: AppHandle,
    webview: tauri::Webview,
    nonce: Option<String>,
    sdp: String,
) -> Result<String, String> {
    require_shell(&app, &webview, nonce.as_deref())?;
    crate::screen::remote_offer(sdp)
}

/// The page ends the share (its Stop, the call left): the leg, the projection and its notification.
#[tauri::command(async)]
pub(crate) fn screen_stop(app: AppHandle, webview: tauri::Webview, nonce: Option<String>) -> Result<(), String> {
    require_shell(&app, &webview, nonce.as_deref())?;
    crate::screen::stop();
    #[cfg(target_os = "android")]
    crate::android::screen_stop()?;
    Ok(())
}

/// The share's state as JSON: the leg's (`leg`) and the capture's (`capture`).
#[tauri::command(async)]
pub(crate) fn screen_status(app: AppHandle, webview: tauri::Webview, nonce: Option<String>) -> Result<String, String> {
    require_shell(&app, &webview, nonce.as_deref())?;
    #[cfg(target_os = "android")]
    let capture = crate::android::screen_state().unwrap_or_else(|_| "null".to_string());
    #[cfg(not(target_os = "android"))]
    let capture = "null".to_string();
    Ok(format!(
        r#"{{"leg":{},"capture":{}}}"#,
        crate::screen::status(),
        capture
    ))
}

// ---- live location from the phone (plans/archive/Location-Sharing.md §3.4, LL3) ----

/// The account of the page asking: the shell's (the current account), or a server page's while it is the current
/// account's (`PageState::account`); none while a navigation is under way or for any other page.
fn page_account(app: &AppHandle, webview: &tauri::Webview) -> Result<String, String> {
    let host = host(app)?;
    let at = webview.url().ok().map(|url| url.origin().ascii_serialization());
    if !matches!(
        at.as_deref(),
        Some(moqui_client_tauri::SHELL_ORIGIN | moqui_client_tauri::APP_ORIGIN)
    ) {
        return Err("Not the app's page".to_string());
    }
    moqui_client::app::ClientHost::page_account(host.as_ref(), crate::host::MAIN)
        .ok_or_else(|| "No account's page".to_string())
}

/// Before a share is started from this phone: the location permission, asked after a dialog that says why when it is
/// not given yet (`LocationShare.allow`: fine and coarse for an exact share, which the person may answer with either,
/// coarse alone for an approximate one). Whether the app may read the location now; false when the person chose Not
/// now. A page of the current account's only. Android's own question is the person's act here; what starts sending is
/// `location_share_start`'s native confirmation. The person's answer is waited for on Tauri's blocking pool, never a
/// runtime worker.
#[tauri::command]
pub(crate) async fn location_allow(
    app: AppHandle,
    webview: tauri::Webview,
    exact: Option<bool>,
) -> Result<bool, String> {
    page_account(&app, &webview)?;
    moqui_client_tauri::commands::blocking(move || {
        #[cfg(target_os = "android")]
        return crate::android::location_allow(exact != Some(false));
        #[cfg(not(target_os = "android"))]
        {
            log::info!("No phone location here to allow (exact: {exact:?})");
            Ok(false)
        }
    })
    .await
}

/// The page's Share (a share it just started, or its Send from this device): the share is sent from this phone by its
/// foreground service (`LocationShareService.kt`, of type `location`), also while the app is in the background, with
/// its notification for as long as it runs. Android starts it only from the app in front, with the location permission
/// and notifications allowed, and only once the person said Send in the app's own dialog (`LocationShare.start`: "Send
/// your location from this phone to Sam until 15:30?", guarded against touches through another app's window), which
/// is the control: a page's script may call this, but sends nothing without the person's answer in a native dialog.
/// The share's words there and in the notification are the server's (`get#AppShare` with the account's device key,
/// [`crate::location::read_share`]), never the page's; the page names only the share. `started`; `declined` when the
/// person said Not now (the page sends nothing either); `unavailable` when the service could not start (the page sends
/// while it is open, as a browser does). A page of the current account's only, for that account, for a share this
/// device sends (Send from this device first). Run on Tauri's blocking pool (`moqui_client_tauri::commands::blocking`):
/// its read of the share is reqwest's blocking client, which panics in a debug build and blocks a runtime worker in
/// release when run on one (the page's promise was then never answered), and the app's dialog is waited for there too.
#[tauri::command]
pub(crate) async fn location_share_start(
    app: AppHandle,
    webview: tauri::Webview,
    share: crate::location::ShareAsk,
) -> Result<String, String> {
    let account = page_account(&app, &webview)?;
    moqui_client_tauri::commands::blocking(move || start_share(&app, &account, &share)).await
}

/// [`location_share_start`]'s work, off the async runtime: the share read with the account's device key, then the
/// app's confirmation and its service. A share begun here is let go again when the start fails or panics after that.
fn start_share(app: &AppHandle, account: &str, share: &crate::location::ShareAsk) -> Result<String, String> {
    let account = account.to_string();
    let share = asked_share(app, &account, share)?;
    // a share already sent from here goes on as it was when the person says Not now (or the service cannot take it);
    // a new one is begun before the service may report it, and let go again unless it starts
    let was = crate::location::sending(&account).contains(&share.share_id);
    let version = share.audience_version;
    if !was {
        crate::location::begin(&account, &share.share_id, share.interval_seconds * 1000, version);
    }
    let start = || -> Result<String, String> {
        #[cfg(target_os = "android")]
        return crate::android::location_start(&share.to_json(&account));
        #[cfg(not(target_os = "android"))]
        {
            log::info!("No location service here for share {}", share.share_id);
            Ok("unavailable".to_string())
        }
    };
    let answer = match std::panic::catch_unwind(std::panic::AssertUnwindSafe(start)) {
        Ok(Ok(answer)) => answer,
        failed => {
            if !was {
                crate::location::forget_share(&account, &share.share_id);
            }
            return match failed {
                Ok(Err(err)) => Err(err),
                _ => Err("The share could not be started here".to_string()),
            };
        }
    };
    if answer == "started" {
        // the audience version the person just confirmed, also for one sent already
        crate::location::begin(&account, &share.share_id, share.interval_seconds * 1000, version);
    } else if !was {
        crate::location::forget_share(&account, &share.share_id);
    }
    Ok(answer)
}

/// The page extended a share sent from this phone: its new end, read from the server with the account's device key, is
/// agreed to with no question (`LocationShare.extendedHere`), as the person chose it here. What counts as the person's
/// Extend is a tap of theirs anywhere in the page shortly before ([`crate::download_ask`], which the native code says),
/// each tap once: the phone does not see which button it was, but the page is the account's server's, which says the
/// share's end and whom it is with. Without a tap, or when anything else of the share changed, the phone asks about the
/// later end as about one made elsewhere. Whether it was taken.
#[tauri::command]
pub(crate) async fn location_share_extended(
    app: AppHandle,
    webview: tauri::Webview,
    share: crate::location::ShareAsk,
) -> Result<bool, String> {
    let account = page_account(&app, &webview)?;
    let gate = crate::download_ask::gate();
    if !gate.take_tap(gate.began(std::time::Instant::now())) {
        return Ok(false);
    }
    moqui_client_tauri::commands::blocking(move || {
        let share = asked_share(&app, &account, &share)?;
        #[cfg(target_os = "android")]
        return crate::android::location_extended(&share.to_json(&account));
        #[cfg(not(target_os = "android"))]
        {
            log::info!("No location service here for share {}", share.share_id);
            Ok(false)
        }
    })
    .await
}

/// The share a page names, read from its server with the device key of `account`.
fn asked_share(
    app: &AppHandle,
    account: &str,
    share: &crate::location::ShareAsk,
) -> Result<crate::location::ShareAsk, String> {
    let state = moqui_client_tauri::state(app)?;
    let signed_in = crate::native::asked(&state.core)
        .into_iter()
        .find(|asked| asked.account.id == account)
        .ok_or("The account is not signed in here")?;
    crate::location::read_share(
        share.share_id.trim(),
        (&signed_in.account, signed_in.key.as_str()),
        &crate::native::LocationPoster(&state.core),
        crate::native::now_ms(),
    )
    .map_err(|refused| refused.reason().to_string())
}

/// The page stopped a share (its Stop), or it is sent from another device or page now: this phone no longer sends it.
#[tauri::command(async)]
pub(crate) fn location_share_stop(app: AppHandle, webview: tauri::Webview, share_id: String) -> Result<(), String> {
    let account = page_account(&app, &webview)?;
    let share_id = clip(&share_id, 64);
    crate::location::forget_share(&account, &share_id);
    #[cfg(target_os = "android")]
    crate::android::location_stop(&account, &share_id)?;
    Ok(())
}

/// The shares of the page's account this phone sends now, by id: on Android the location service's own list
/// (`LocationShare.sending`), which is what sends, so the page never says "sent from this phone" while nothing does.
#[tauri::command(async)]
pub(crate) fn location_share_status(app: AppHandle, webview: tauri::Webview) -> Result<Vec<String>, String> {
    let account = page_account(&app, &webview)?;
    #[cfg(target_os = "android")]
    return serde_json::from_str(&crate::android::location_sending(&account)?).map_err(|err| err.to_string());
    #[cfg(not(target_os = "android"))]
    Ok(crate::location::sending(&account))
}

/// The most bytes of a `sim_*` command's arguments (a compose's text, a page of the server's calls): a file goes by the
/// store (`file_save`), by its name.
pub(crate) const SIM_ARGS_MAX: usize = 256 * 1024;

/// A `sim_*` command's arguments: a JSON object of at most [`SIM_ARGS_MAX`] bytes, `{}` for none.
pub(crate) fn sim_args(args: Option<serde_json::Value>) -> Result<serde_json::Value, String> {
    let args = args.unwrap_or_else(|| serde_json::json!({}));
    if !args.is_object() {
        return Err("A phone command's arguments are a JSON object".to_string());
    }
    if args.to_string().len() > SIM_ARGS_MAX {
        return Err("A phone command's arguments are too large".to_string());
    }
    Ok(args)
}

/// A `sim_*` command (plans/archive/Comms-Messaging2.md §2, §3, the phone APK): the shell's page only, by its nonce; its work
/// (`crate::sim`) with the current account and the page's arguments, on Tauri's blocking pool, since a plugin may wait
/// for the person (a role's dialog) or the phone's provider. In a build without the part, `{unavailable: true}`.
async fn sim_command(
    app: AppHandle,
    webview: tauri::Webview,
    nonce: Option<String>,
    args: Option<serde_json::Value>,
    work: fn(Option<&str>, &serde_json::Value) -> Result<serde_json::Value, String>,
) -> Result<serde_json::Value, String> {
    let host = host(&app)?;
    if !moqui_client_tauri::ShellHost::is_shell_page(host.as_ref(), &webview, nonce.as_deref()) {
        return Err("Not the shell's page".to_string());
    }
    let args = sim_args(args)?;
    let account = host.signed_in();
    moqui_client_tauri::commands::blocking(move || work(account.as_deref(), &args)).await
}

/// The phone APK's parts: `{sms: {built, held, syncAccount, lost, otherAppInstalled, mmsMobileData}, dialer: {built,
/// held}}`, or `{unavailable: true}` in the default APK (the shell's phone check shows its rows only then); with
/// `{refreshScreening: true}`, the Blocked list's copy fetched again first. The shell's page only.
#[tauri::command]
pub(crate) async fn sim_state(
    app: AppHandle,
    webview: tauri::Webview,
    nonce: Option<String>,
    args: Option<serde_json::Value>,
) -> Result<serde_json::Value, String> {
    sim_command(app, webview, nonce, args, |account, args| {
        Ok(crate::sim::state_with(account, args))
    })
    .await
}

/// Make the app the default SMS app (`{role: "sms"}`, after the RCS warning) or phone app (`{role: "dialer"}`, after
/// its dialog): `{state}` when the person answered. The shell's page only.
#[tauri::command]
pub(crate) async fn sim_role_request(
    app: AppHandle,
    webview: tauri::Webview,
    nonce: Option<String>,
    args: Option<serde_json::Value>,
) -> Result<serde_json::Value, String> {
    sim_command(app, webview, nonce, args, crate::sim::role_request).await
}

/// The SIM threads' sync to the current account's server on (`{on: true}`) or off (`{on: false, deleteRooms}`). The
/// shell's page only.
#[tauri::command]
pub(crate) async fn sim_sync_set(
    app: AppHandle,
    webview: tauri::Webview,
    nonce: Option<String>,
    args: Option<serde_json::Value>,
) -> Result<serde_json::Value, String> {
    sim_command(app, webview, nonce, args, crate::sim::sync_set).await
}

/// The SIM threads' import to the server again from the start. The shell's page only.
#[tauri::command]
pub(crate) async fn sim_import(
    app: AppHandle,
    webview: tauri::Webview,
    nonce: Option<String>,
    args: Option<serde_json::Value>,
) -> Result<serde_json::Value, String> {
    sim_command(app, webview, nonce, args, crate::sim::import).await
}

/// The phone's SIMs (`[{subId, slot, carrier, number, countryIso}]`). The shell's page only.
#[tauri::command]
pub(crate) async fn sim_lines(
    app: AppHandle,
    webview: tauri::Webview,
    nonce: Option<String>,
    args: Option<serde_json::Value>,
) -> Result<serde_json::Value, String> {
    sim_command(app, webview, nonce, args, crate::sim::lines).await
}

/// The SIM threads by their last message (`{before, limit}`). The shell's page only.
#[tauri::command]
pub(crate) async fn sim_threads(
    app: AppHandle,
    webview: tauri::Webview,
    nonce: Option<String>,
    args: Option<serde_json::Value>,
) -> Result<serde_json::Value, String> {
    sim_command(app, webview, nonce, args, crate::sim::threads).await
}

/// A page of a SIM thread's messages (`{threadId, before, limit}`). The shell's page only.
#[tauri::command]
pub(crate) async fn sim_thread(
    app: AppHandle,
    webview: tauri::Webview,
    nonce: Option<String>,
    args: Option<serde_json::Value>,
) -> Result<serde_json::Value, String> {
    sim_command(app, webview, nonce, args, crate::sim::thread).await
}

/// A text or an MMS on the SIM (`{numbers, text, files, subId, threadId}`). The shell's page only.
#[tauri::command]
pub(crate) async fn sim_send(
    app: AppHandle,
    webview: tauri::Webview,
    nonce: Option<String>,
    args: Option<serde_json::Value>,
) -> Result<serde_json::Value, String> {
    sim_command(app, webview, nonce, args, crate::sim::send).await
}

/// A SIM thread read (`{threadId}`). The shell's page only.
#[tauri::command]
pub(crate) async fn sim_read(
    app: AppHandle,
    webview: tauri::Webview,
    nonce: Option<String>,
    args: Option<serde_json::Value>,
) -> Result<serde_json::Value, String> {
    sim_command(app, webview, nonce, args, crate::sim::read).await
}

/// A SIM thread, or messages of it, deleted from the phone (`{threadId, messageIds}`). The shell's page only.
#[tauri::command]
pub(crate) async fn sim_delete(
    app: AppHandle,
    webview: tauri::Webview,
    nonce: Option<String>,
    args: Option<serde_json::Value>,
) -> Result<serde_json::Value, String> {
    sim_command(app, webview, nonce, args, crate::sim::delete).await
}

/// The Dialer's Call, to the host first (`{number, line}`): `{state: placed}` (on a SIM, or an emergency number) or
/// `{state: goOn}`, and `{unavailable: true}` in a build without the phone app, where the page goes on as well. The
/// shell's page only.
#[tauri::command]
pub(crate) async fn sim_dial(
    app: AppHandle,
    webview: tauri::Webview,
    nonce: Option<String>,
    args: Option<serde_json::Value>,
) -> Result<serde_json::Value, String> {
    sim_command(app, webview, nonce, args, crate::sim::dial).await
}

/// The Dialer's Recents (`{serverCalls, before, limit}`): the server's page of calls merged with the phone's call log.
/// The shell's page only.
#[tauri::command]
pub(crate) async fn sim_call_log(
    app: AppHandle,
    webview: tauri::Webview,
    nonce: Option<String>,
    args: Option<serde_json::Value>,
) -> Result<serde_json::Value, String> {
    sim_command(app, webview, nonce, args, crate::sim::call_log).await
}

/// The hosts of Overture's public data: its catalog, the releases' Parquet files and the tile archives.
const OVERTURE_HOSTS: [&str; 3] = [
    "stac.overturemaps.org",
    "overturemaps-us-west-2.s3.us-west-2.amazonaws.com",
    "overturemaps-extras-us-west-2.s3.us-west-2.amazonaws.com",
];
/// The tile archives a region is read from.
const OVERTURE_TILES: [&str; 4] = [
    "addresses.pmtiles",
    "base.pmtiles",
    "places.pmtiles",
    "transportation.pmtiles",
];
/// The most bytes one read asks of a Parquet file or a tile archive.
const OVERTURE_RANGE_MAX: u64 = 2_097_152;

/// The request headers of a read of Overture's public data, when `url` is one the shell may read: a catalog's JSON
/// whole, a release's Parquet file or a tile archive only as a range of bytes `start..end`. The User-Agent is the same
/// for every phone and user; the catalog answers 403 to a request without one.
pub(crate) fn overture_headers(
    url: &str,
    start: Option<u64>,
    end: Option<u64>,
) -> Result<Vec<(String, String)>, String> {
    let parsed = crate::web::allowed_url(url, &OVERTURE_HOSTS.map(str::to_string))?;
    if parsed.query().is_some() || parsed.fragment().is_some() {
        return Err("Expected a public Overture asset".into());
    }
    let host = parsed.host_str().unwrap_or_default();
    let path = parsed.path();
    let name = path.rsplit('/').next().unwrap_or_default();
    let mut headers = vec![("user-agent".to_string(), "MRMoqui/1.0 (offline maps)".to_string())];
    match (start, end) {
        (None, None) if host == OVERTURE_HOSTS[0] && path.ends_with(".json") => {}
        (Some(start), Some(end))
            if end > start
                && end - start <= OVERTURE_RANGE_MAX
                && ((host == OVERTURE_HOSTS[1] && path.starts_with("/release/") && path.ends_with(".parquet"))
                    || (host == OVERTURE_HOSTS[2]
                        && path.starts_with("/tiles/")
                        && OVERTURE_TILES.contains(&name))) =>
        {
            headers.push(("range".to_string(), format!("bytes={start}-{}", end - 1)));
        }
        _ => return Err("Invalid Overture asset or byte range".into()),
    }
    Ok(headers)
}

/// Download public Overture catalog JSON or bounded ranges of geographic data ([`overture_headers`]).
/// Only the signed app shell can request this. Never forward account headers or cookies.
#[tauri::command]
pub(crate) async fn overture_read(
    app: AppHandle,
    webview: tauri::Webview,
    nonce: Option<String>,
    url: String,
    start: Option<u64>,
    end: Option<u64>,
) -> Result<crate::web::WebAnswer, String> {
    let host = host(&app)?;
    if !moqui_client_tauri::ShellHost::is_shell_page(host.as_ref(), &webview, nonce.as_deref()) {
        return Err("Only the application shell can download a region".into());
    }
    let headers = overture_headers(&url, start, end)?;
    let hosts = OVERTURE_HOSTS.map(str::to_string);
    tauri::async_runtime::spawn_blocking(move || crate::web::request("GET", &url, &headers, None, &hosts))
        .await
        .map_err(|err| format!("Region download stopped: {err}"))?
}

#[cfg(test)]
#[path = "commands_tests.rs"]
mod tests;
