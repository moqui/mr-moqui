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

//! What a web tab's page or server asks of the user, answered in the chrome, never in the page (plans/archive/Autofill-Tools.md
//! §3.1, §3.6): a permission (the camera, the microphone, the location), asked per site with its origin, answered
//! once, for the site or blocked for the site, and kept in the profile ([`store::permissions`]; a private tab keeps
//! nothing); a server's HTTP authentication, answered from the vault's sign-ins for that exact origin or typed; a
//! find in the page; a `mailto:`, `tel:` or `sip:` link the user followed there, which opens the app's Compose or Dialer
//! once the user says so; and the keys of a tab the chrome takes before the page (find, the address line, a new tab, close).
//!
//! The runtime's hooks (`tauri_runtime_cef::WebContentHooks`) call here on CEF's UI thread: nothing here waits, and a
//! webview's getters are never called from them.

use std::sync::{Arc, Mutex};

use serde_json::{json, Value};
use tauri::webview::PermissionKind;
use tauri::{AppHandle, Manager};
use tauri_runtime_cef::{WebAuthAsk, WebContentHooks, WebFindResult, WebKey, WebPermissionAsk};

use super::{chrome, store};

/// The most permission requests, and the most sign-ins, of a tab that wait at once; one more is refused.
const ASKS_MAX: usize = 20;

/// The kinds a site may be asked for, by the name the store and the chrome know them by. Any other kind is refused
/// without asking (notifications among them: a web tab's notifications have no way to the OS here).
pub(crate) const ASKABLE: [(PermissionKind, &str); 3] = [
    (PermissionKind::Camera, "camera"),
    (PermissionKind::Microphone, "microphone"),
    (PermissionKind::Geolocation, "location"),
];

/// The name of an askable kind.
pub(crate) fn kind_name(kind: PermissionKind) -> Option<&'static str> {
    ASKABLE.iter().find(|(k, _)| *k == kind).map(|(_, name)| *name)
}

/// The kind of a name.
pub(crate) fn kind_of(name: &str) -> Option<PermissionKind> {
    ASKABLE.iter().find(|(_, n)| *n == name).map(|(kind, _)| *kind)
}

/// What the chrome says a page asked for and was refused.
fn refused_text(kind: PermissionKind) -> &'static str {
    match kind {
        PermissionKind::Camera => "the camera",
        PermissionKind::Microphone => "the microphone",
        PermissionKind::DisplayCapture => "the screen",
        PermissionKind::Geolocation => "your location",
        PermissionKind::Notifications => "notifications",
        _ => "a permission",
    }
}

/// How a site's request is decided before the user is asked: by the answers kept for each of its kinds.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum Decided {
    /// Every kind is allowed for the site.
    Allow,
    /// One kind is blocked for the site, or is not one a site may be asked for.
    Refuse,
    /// The user is asked.
    Ask,
}

/// The decision for `names` (`None` for a kind no site is asked for) by the answers kept.
pub(crate) fn decide(entries: &[Value], origin: &str, names: &[Option<&str>]) -> Decided {
    if names.is_empty() || origin.is_empty() || names.iter().any(Option::is_none) {
        return Decided::Refuse;
    }
    let answers: Vec<Option<&str>> = names
        .iter()
        .flatten()
        .map(|name| store::remembered(entries, origin, name))
        .collect();
    if answers.contains(&Some(store::BLOCK)) {
        Decided::Refuse
    } else if answers.iter().all(|answer| *answer == Some(store::ALLOW)) {
        Decided::Allow
    } else {
        Decided::Ask
    }
}

/// A permission request waiting for the user.
struct PendingPermission {
    id: u64,
    tab: String,
    profile: String,
    private: bool,
    /// The requesting origin, `scheme://host[:port]`.
    origin: String,
    ask: Arc<WebPermissionAsk>,
}

/// An HTTP authentication waiting for the user.
struct PendingAuth {
    id: u64,
    tab: String,
    ask: Arc<WebAuthAsk>,
}

/// A link of a page the app would open, waiting for the user: one for a tab, the last.
#[derive(Debug, Clone)]
struct PendingLink {
    id: u64,
    tab: String,
    /// The origin of the page that has it (its address when it has none).
    origin: String,
    url: tauri::Url,
}

/// A grant the user gave once on the prompt path, which Chromium stored: taken back when its tab closes or leaves
/// the site.
struct Once {
    tab: String,
    origin: String,
    kinds: Vec<PermissionKind>,
}

/// What waits for the user, and the grants to take back.
#[derive(Default)]
pub(crate) struct Asks {
    next: u64,
    permissions: Vec<PendingPermission>,
    auths: Vec<PendingAuth>,
    links: Vec<PendingLink>,
    once: Vec<Once>,
}

fn asks(app: &AppHandle) -> &Mutex<Asks> {
    &app.state::<SiteState>().inner().0
}

/// The asks' state, managed by the app.
#[derive(Default)]
pub(crate) struct SiteState(pub(crate) Mutex<Asks>);

/// The runtime's hooks for web tab `label`.
pub(crate) fn hooks(app: &AppHandle, label: &str) -> WebContentHooks {
    let (keys, left, finds, permissions, auths) = (app.clone(), app.clone(), app.clone(), app.clone(), app.clone());
    let (key_label, left_label, find_label, permission_label, auth_label) = (
        label.to_string(),
        label.to_string(),
        label.to_string(),
        label.to_string(),
        label.to_string(),
    );
    WebContentHooks {
        key: Some(Arc::new(move |key| tab_key(&keys, &key_label, key))),
        key_left: Some(Arc::new(move |key| {
            super::keys::page_first(key) && super::keys::pressed(&left, &left_label, key)
        })),
        find_result: Some(Arc::new(move |result| found(&finds, &find_label, result))),
        permission: Some(Arc::new(move |ask| {
            permission_asked(&permissions, &permission_label, ask)
        })),
        auth: Some(Arc::new(move |ask| auth_asked(&auths, &auth_label, ask))),
        ..WebContentHooks::default()
    }
}

/// A page asked for a permission: decided by the answers kept for its site, else asked in the chrome.
fn permission_asked(app: &AppHandle, label: &str, ask: Arc<WebPermissionAsk>) {
    let Some(tab) = super::tab_of(app, label) else {
        ask.refuse();
        return;
    };
    // Chromium names the origin as a URL (`http://host:port/`): kept and shown as the origin
    let origin = super::fill::origin_of(&ask.origin).unwrap_or_default();
    let names: Vec<Option<&str>> = ask.kinds.iter().map(|kind| kind_name(*kind)).collect();
    let entries = if tab.private {
        Vec::new()
    } else {
        super::root(app)
            .map(|root| store::permissions(&root, &tab.profile))
            .unwrap_or_default()
    };
    match decide(&entries, &origin, &names) {
        Decided::Allow => ask.allow(true),
        Decided::Refuse => {
            note_refused(app, label, &ask.kinds);
            ask.refuse();
        }
        Decided::Ask => {
            {
                let mut asks = moqui_lib::sync::lock(asks(app));
                if asks.permissions.iter().filter(|pending| pending.tab == label).count() >= ASKS_MAX {
                    drop(asks);
                    ask.refuse();
                    return;
                }
                asks.next += 1;
                let id = asks.next;
                asks.permissions.push(PendingPermission {
                    id,
                    tab: label.to_string(),
                    profile: tab.profile.clone(),
                    private: tab.private,
                    origin,
                    ask,
                });
            }
            chrome::tell(app);
        }
    }
}

fn note_refused(app: &AppHandle, label: &str, kinds: &[PermissionKind]) {
    for kind in kinds {
        note(app, label, refused_text(*kind));
    }
}

/// Note for the chrome to say that the page of tab `label` was not given `what`.
pub(crate) fn note(app: &AppHandle, label: &str, what: &str) {
    if super::tab_of(app, label).is_none_or(|tab| tab.refused.iter().any(|asked| asked == what)) {
        return;
    }
    super::changed(app, label, |tab| tab.refused.push(what.to_string()));
}

/// The page of tab `label` goes to `url`, a link the app opens (`mailto:`, `tel:`, `sip:`): the chrome asks the user,
/// naming the site, when it comes of something they did in the page (`by_user`); else it is only noted.
pub(crate) fn link_asked(app: &AppHandle, label: &str, url: &tauri::Url, by_user: bool) {
    let Some(tab) = super::tab_of(app, label) else {
        return;
    };
    if !by_user {
        note(
            app,
            label,
            if url.scheme() == "mailto" {
                "opening an email"
            } else {
                "starting a call"
            },
        );
        return;
    }
    {
        let mut asks = moqui_lib::sync::lock(asks(app));
        asks.next += 1;
        let id = asks.next;
        asks.links.retain(|pending| pending.tab != label);
        asks.links.push(PendingLink {
            id,
            tab: label.to_string(),
            origin: super::fill::origin_of(&tab.url).unwrap_or(tab.url),
            url: url.clone(),
        });
    }
    chrome::tell(app);
}

/// The user's answer to link `id`: open it in the app, which comes in front of the tab, or not.
pub(crate) fn answer_link(app: &AppHandle, id: u64, open: bool) -> Result<(), String> {
    let pending = {
        let mut asks = moqui_lib::sync::lock(asks(app));
        let at = asks
            .links
            .iter()
            .position(|pending| pending.id == id)
            .ok_or("That link is no longer waiting")?;
        asks.links.remove(at)
    };
    if open {
        crate::os::opened(app, vec![pending.url]);
        super::show_home(app);
    } else {
        chrome::tell(app);
    }
    Ok(())
}

/// The user's answer to permission request `id`: `once`, `site` (allowed for the site) or `block` (blocked for the
/// site). Kept in the profile but for a private tab and for `once`.
pub(crate) fn answer_permission(app: &AppHandle, id: u64, answer: &str) -> Result<(), String> {
    let pending = {
        let mut asks = moqui_lib::sync::lock(asks(app));
        let at = asks
            .permissions
            .iter()
            .position(|pending| pending.id == id)
            .ok_or("That request is no longer waiting")?;
        asks.permissions.remove(at)
    };
    let ask = Arc::clone(&pending.ask);
    let keep = |answer: &str| {
        if pending.private {
            return;
        }
        if let Some(root) = super::root(app) {
            let mut entries = store::permissions(&root, &pending.profile);
            for name in ask.kinds.iter().filter_map(|kind| kind_name(*kind)) {
                store::remember(
                    &mut entries,
                    &pending.origin,
                    name,
                    answer,
                    moqui_client::vault::now_ms() as u64,
                );
            }
            store::save_permissions(&root, &pending.profile, &entries);
        }
    };
    // the answer on CEF's UI thread, where Chromium's request is resolved
    let on_ui = |reply: Box<dyn FnOnce() + Send>| match app.get_webview(&pending.tab) {
        Some(webview) => {
            if let Err(err) = webview.with_webview(move |_| reply()) {
                tracing::warn!("A permission answer was not given on the browser's thread: {err}");
            }
        }
        None => reply(),
    };
    let private = pending.private;
    match answer {
        "once" => {
            let asked = Arc::clone(&ask);
            on_ui(Box::new(move || asked.allow(false)));
            if !ask.media {
                // the prompt path's grant is stored by Chromium: taken back when the tab closes or leaves the site
                moqui_lib::sync::lock(asks(app)).once.push(Once {
                    tab: pending.tab.clone(),
                    origin: pending.origin.clone(),
                    kinds: ask.kinds.clone(),
                });
            }
        }
        "site" => {
            keep(store::ALLOW);
            let asked = Arc::clone(&ask);
            on_ui(Box::new(move || asked.allow(!private)));
        }
        "block" => {
            keep(store::BLOCK);
            note_refused(app, &pending.tab, &ask.kinds);
            let asked = Arc::clone(&ask);
            on_ui(Box::new(move || asked.refuse()));
        }
        other => return Err(format!("No answer {other}")),
    }
    chrome::tell(app);
    Ok(())
}

/// A server asked for HTTP authentication: the chrome asks the user, with the vault's sign-ins for its origin.
fn auth_asked(app: &AppHandle, label: &str, ask: Arc<WebAuthAsk>) {
    if ask.proxy || super::tab_of(app, label).is_none() {
        // a proxy's request: the app sets no proxy for web tabs, so it is not one the user chose
        ask.cancel();
        return;
    }
    {
        let mut asks = moqui_lib::sync::lock(asks(app));
        if asks.auths.iter().filter(|pending| pending.tab == label).count() >= ASKS_MAX {
            drop(asks);
            ask.cancel();
            return;
        }
        asks.next += 1;
        let id = asks.next;
        asks.auths.push(PendingAuth {
            id,
            tab: label.to_string(),
            ask,
        });
    }
    chrome::tell(app);
}

fn pending_auth(app: &AppHandle, id: u64) -> Result<Arc<WebAuthAsk>, String> {
    moqui_lib::sync::lock(asks(app))
        .auths
        .iter()
        .find(|pending| pending.id == id)
        .map(|pending| Arc::clone(&pending.ask))
        .ok_or_else(|| "That sign-in is no longer asked for".to_string())
}

fn take_auth(app: &AppHandle, id: u64) -> Option<Arc<WebAuthAsk>> {
    let mut asks = moqui_lib::sync::lock(asks(app));
    let at = asks.auths.iter().position(|pending| pending.id == id)?;
    Some(asks.auths.remove(at).ask)
}

/// The sign-ins of the vault for authentication `id`'s exact origin (§3.4: an `http` origin only by an item's
/// `origin` mode), as the picker lists them; locked, says so.
pub(crate) fn auth_matches(app: &AppHandle, id: u64) -> Result<Value, String> {
    let ask = pending_auth(app, id)?;
    let host = crate::tools::host::host(app)?;
    let vaults = host.vaults();
    if vaults.host_status(&host.account)["open"] != json!(true) {
        return Ok(json!({ "locked": true, "matches": [] }));
    }
    let page = format!("{}/", ask.origin);
    let matches: Vec<Value> = vaults
        .host_matches(&host.account, &page, &page)
        .into_iter()
        .map(|(item, candidate)| {
            let mut shown = item.to_json();
            shown["matched"] = json!(candidate.uri);
            shown["insecure"] = json!(candidate.insecure);
            shown
        })
        .collect();
    Ok(json!({ "locked": false, "matches": matches }))
}

/// Answer authentication `id` with a sign-in of the vault that matches its origin, its use recorded for a vault
/// others hold.
pub(crate) fn auth_fill(app: &AppHandle, id: u64, vault_id: &str, item_id: &str) -> Result<(), String> {
    let ask = pending_auth(app, id)?;
    let host = crate::tools::host::host(app)?;
    let vaults = host.vaults();
    let page = format!("{}/", ask.origin);
    let (item, candidate) = vaults
        .host_matches(&host.account, &page, &page)
        .into_iter()
        .find(|(item, _)| item.vault_id == vault_id && item.item_id == item_id)
        .ok_or("That sign-in is not for this site")?;
    let username = item.shown["username"].as_str().unwrap_or("").to_string();
    let password = vaults.host_field(&host.account, vault_id, item_id, "password")?;
    let Some(ask) = take_auth(app, id) else {
        return Err("That sign-in is no longer asked for".to_string());
    };
    ask.answer(&username, &password);
    if let Ok(rest) = host.rest() {
        if let Err(err) = vaults.host_record_use(rest, &item, "VeItemFill", Some(&candidate.uri)) {
            tracing::warn!("The sign-in was not recorded in the vault's events: {err}");
        }
    }
    chrome::tell(app);
    Ok(())
}

/// Answer authentication `id` with what the user typed in the chrome, or cancel it (`None`).
pub(crate) fn auth_answer(app: &AppHandle, id: u64, typed: Option<(&str, &str)>) -> Result<(), String> {
    let ask = take_auth(app, id).ok_or("That sign-in is no longer asked for")?;
    match typed {
        Some((username, password)) => ask.answer(username, password),
        None => ask.cancel(),
    }
    chrome::tell(app);
    Ok(())
}

/// What waits for the user in tab `label`, for the chrome: the permission requests and the authentications.
pub(crate) fn state_of(app: &AppHandle, label: &str) -> Value {
    let asks = moqui_lib::sync::lock(asks(app));
    let permissions: Vec<Value> = asks
        .permissions
        .iter()
        .filter(|pending| pending.tab == label)
        .map(|pending| {
            let kinds: Vec<&str> = pending.ask.kinds.iter().filter_map(|kind| kind_name(*kind)).collect();
            json!({ "id": pending.id, "origin": pending.origin, "site": site_names(&pending.origin),
                    "kinds": kinds, "private": pending.private })
        })
        .collect();
    let auths: Vec<Value> = asks
        .auths
        .iter()
        .filter(|pending| pending.tab == label)
        .map(|pending| {
            json!({ "id": pending.id, "origin": pending.ask.origin, "site": site_names(&pending.ask.origin),
                    "realm": crate::bridge::clip(&pending.ask.realm, 200), "scheme": pending.ask.scheme })
        })
        .collect();
    let links: Vec<Value> = asks
        .links
        .iter()
        .filter(|pending| pending.tab == label)
        .map(|pending| {
            json!({ "id": pending.id, "origin": pending.origin, "site": site_names(&pending.origin),
                    "mail": pending.url.scheme() == "mailto", "to": crate::os::links::whom(&pending.url) })
        })
        .collect();
    json!({ "permissions": permissions, "auths": auths, "links": links })
}

/// An origin as the chrome names it: its host's Unicode form, with the ASCII form beside it when they differ (§3.4,
/// a name outside ASCII).
pub(crate) fn site_names(origin: &str) -> Value {
    let Ok(url) = tauri::Url::parse(origin) else {
        return json!({ "ascii": origin, "unicode": origin });
    };
    let ascii = url.host_str().unwrap_or("").to_string();
    let unicode = moqui_vault::fill::site::unicode_host(&ascii);
    json!({ "ascii": ascii, "unicode": unicode })
}

/// Tab `label` closed or left its site (`origin` it is on now, none when closed): what waited for it goes (dropped
/// unanswered, a permission is refused and an authentication cancelled), and a grant given once is taken back.
pub(crate) fn tab_moved(app: &AppHandle, label: &str, origin: Option<&str>) {
    let (taken_back, dropped) = {
        let mut asks = moqui_lib::sync::lock(asks(app));
        let before = asks.permissions.len() + asks.auths.len() + asks.links.len();
        // a link is of its page, also one of the same site
        asks.links.retain(|pending| pending.tab != label);
        asks.permissions
            .retain(|pending| pending.tab != label || origin.is_some_and(|now| now == pending.origin));
        asks.auths
            .retain(|pending| pending.tab != label || origin.is_some_and(|now| now == pending.ask.origin));
        let dropped = before != asks.permissions.len() + asks.auths.len() + asks.links.len();
        let (gone, kept): (Vec<Once>, Vec<Once>) = std::mem::take(&mut asks.once)
            .into_iter()
            .partition(|once| once.tab == label && origin.is_none_or(|now| now != once.origin));
        asks.once = kept;
        (gone, dropped)
    };
    if !taken_back.is_empty() {
        if let Some(webview) = app.get_webview(label) {
            reset(
                &webview,
                taken_back.into_iter().map(|once| (once.origin, once.kinds)).collect(),
            );
        }
    }
    if dropped {
        chrome::tell(app);
    }
}

/// Chromium's stored grants of these kinds for these origins set back to ask, in `webview`'s profile.
pub(crate) fn reset(webview: &tauri::Webview, grants: Vec<(String, Vec<PermissionKind>)>) {
    let done = webview.with_webview(move |platform| {
        if let Some(cef) = platform.downcast_ref::<tauri_runtime_cef::Webview>() {
            for (origin, kinds) in &grants {
                cef.reset_permissions(origin, kinds);
            }
        }
    });
    if let Err(err) = done {
        tracing::warn!("A site's permission was not taken back: {err}");
    }
}

/// A tab of `profile` opened: the grants the user forgot since are taken back in its profile.
pub(crate) fn profile_opened(app: &AppHandle, webview: &tauri::Webview, profile: &str) {
    let Some(root) = super::root(app) else {
        return;
    };
    let mut entries = store::permissions(&root, profile);
    let resets = store::take_resets(&mut entries);
    if resets.is_empty() {
        return;
    }
    store::save_permissions(&root, profile, &entries);
    reset(
        webview,
        resets
            .into_iter()
            .filter_map(|(origin, name)| kind_of(&name).map(|kind| (origin, vec![kind])))
            .collect(),
    );
}

/// The answers kept for the profile now, for the chrome's settings.
pub(crate) fn kept(app: &AppHandle, profile: &str) -> Vec<Value> {
    super::root(app)
        .map(|root| store::permissions(&root, profile))
        .unwrap_or_default()
        .into_iter()
        .filter(|entry| entry["answer"] != json!(store::RESET))
        .map(|mut entry| {
            entry["site"] = site_names(entry["origin"].as_str().unwrap_or(""));
            entry
        })
        .collect()
}

/// The user forgot an answer for a site: a block goes, an allow is taken back now in an open tab of the profile, or
/// when one next opens.
pub(crate) fn forget(app: &AppHandle, profile: &str, origin: &str, name: &str) -> Result<(), String> {
    let root = super::root(app).ok_or("No config folder")?;
    let mut entries = store::permissions(&root, profile);
    store::forget(&mut entries, origin, name);
    let open = moqui_lib::sync::lock(&super::browser(app).tabs)
        .all()
        .find(|(_, tab)| tab.kind == super::Kind::Web && tab.profile == profile && !tab.private)
        .map(|(_, tab)| tab.label.clone());
    if let (Some(label), Some(kind)) = (open, kind_of(name)) {
        if let Some(webview) = app.get_webview(&label) {
            store::take_resets(&mut entries);
            reset(&webview, vec![(origin.to_string(), vec![kind])]);
        }
    }
    store::save_permissions(&root, profile, &entries);
    chrome::tell(app);
    Ok(())
}

/// What a key of a website does in the chrome, before the page sees it: `find` (⌘F or Ctrl+F), `address` (⌘L); any other
/// key is the tabs' (`keys::action`) or the page's.
pub(crate) fn key_action(key: &WebKey) -> Option<&'static str> {
    if !key.down || !key.primary() || key.alt {
        return None;
    }
    match (key.key_code, key.shift) {
        (70, false) => Some("find"),
        (76, false) => Some("address"),
        _ => None,
    }
}

/// A key of tab `label`: the chrome's when it names one of its actions (or Escape while a find is open), else the
/// page's.
fn tab_key(app: &AppHandle, label: &str, key: &WebKey) -> bool {
    if !super::keys::page_first(key) && super::keys::pressed(app, label, key) {
        return true;
    }
    let Some(tab) = super::tab_of(app, label) else {
        return false;
    };
    let finding = tab.find.is_some();
    let action = match key_action(key) {
        Some(action) => action,
        None if finding && key.down && key.key_code == 27 => "find-close",
        None => return false,
    };
    // the chrome runs it and takes the keyboard, off this thread (CEF's UI thread)
    let (handle, tab) = (app.clone(), tab.id);
    tauri::async_runtime::spawn(async move {
        let window = super::window_of(&handle, tab);
        if let Some(chrome) = handle.get_webview(&chrome::label_in(&window)) {
            let _ = chrome.eval(format!("window.browserKey && window.browserKey({})", json!(action)));
            let _ = chrome.set_focus();
        }
    });
    true
}

/// A find's result for tab `label`.
fn found(app: &AppHandle, label: &str, result: WebFindResult) {
    super::changed(app, label, |tab| {
        if let Some(find) = tab.find.as_mut() {
            find.count = result.count;
            find.active = result.active;
        }
    });
}

#[cfg(test)]
#[path = "site_tests.rs"]
mod tests;
