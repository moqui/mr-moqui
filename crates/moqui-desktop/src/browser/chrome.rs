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

//! The chrome of a window's tabs (plans/archive/Autofill-Tools.md §3.1, D2): the app's own bundled page
//! (`splash/chrome.html`) in a webview of the window above the tabs, with the tab strip, and over a website the address
//! line, the page's actions and the side panel's button; in the main window the shell's counts and the call chip too. It is not a server's page, so what it says about a site
//! does not depend on code a server sent. Its `browser_*` commands are its webview's alone, on its own page.

use std::collections::BTreeMap;
use std::sync::atomic::Ordering;
use std::time::Duration;

use serde_json::{json, Value};
use tauri::ipc::CapabilityBuilder;
use tauri::webview::NewWindowResponse;
use tauri::{AppHandle, LogicalPosition, LogicalSize, Manager, Url, Webview, WebviewBuilder, WebviewUrl, Window};

use tauri_runtime_cef::WebviewBuilderCefExt;

use super::{guard, store};

/// The label of the main window's chrome; another window's ends with that window's (`chrome-win-1`).
pub(crate) const CHROME: &str = "chrome";

/// The label of the chrome of `window`.
pub(crate) fn label_in(window: &str) -> String {
    if window == super::MAIN {
        CHROME.to_string()
    } else {
        format!("{CHROME}-{window}")
    }
}

/// How long [`tell_soon`] waits for more.
const TELL_AFTER: Duration = Duration::from_millis(80);

/// The chrome's commands, each granted to its webview alone.
pub(crate) const PERMISSIONS: [&str; 44] = [
    "allow-browser-state",
    "allow-browser-new-tab",
    "allow-browser-move",
    "allow-browser-place",
    "allow-browser-open",
    "allow-browser-close",
    "allow-browser-select",
    "allow-browser-navigate",
    "allow-browser-go",
    "allow-browser-panel",
    "allow-browser-expand",
    "allow-browser-bookmark",
    "allow-browser-bookmarks",
    "allow-browser-history",
    "allow-browser-clear-history",
    "allow-browser-settings",
    "allow-browser-call",
    "allow-browser-fill-scan",
    "allow-browser-fill",
    "allow-browser-fill-code",
    "allow-browser-fill-text-code",
    "allow-browser-fill-add-site",
    "allow-browser-fill-unlock",
    "allow-browser-fill-profile",
    "allow-browser-fill-save",
    "allow-browser-fill-generate",
    "allow-browser-fill-contacts",
    "allow-browser-fill-contact",
    "allow-browser-keep",
    "allow-browser-quick-create",
    "allow-browser-find",
    "allow-browser-find-stop",
    "allow-browser-permission",
    "allow-browser-permissions",
    "allow-browser-permission-forget",
    "allow-browser-auth-matches",
    "allow-browser-auth-fill",
    "allow-browser-auth-answer",
    "allow-browser-keep-places",
    "allow-browser-keep-file",
    "allow-browser-share",
    "allow-browser-assist",
    "allow-browser-passkey",
    "allow-browser-link",
];

/// What a page's actions in the chrome do to the tab in front.
pub(crate) const GO: [&str; 9] = [
    "back",
    "forward",
    "reload",
    "stop",
    "print",
    "zoom-in",
    "zoom-out",
    "zoom-reset",
    "external",
];

/// The chrome's capability: its commands, to the app's own page in its webview (Tauri counts it as local).
pub(crate) fn capability() -> CapabilityBuilder {
    PERMISSIONS.iter().fold(
        CapabilityBuilder::new("browser-chrome")
            .local(true)
            .webview(CHROME)
            .webview(format!("{CHROME}-*")),
        |capability, permission| capability.permission(*permission),
    )
}

/// The shell's counts, as it last told them (`set_counts`), for the chrome's badges.
#[derive(Default)]
pub(crate) struct Counts(pub(crate) std::sync::Mutex<BTreeMap<String, f64>>);

/// The shell told its counts: the chrome shows them.
pub(crate) fn counts(app: &AppHandle, counts: &std::collections::HashMap<String, f64>) {
    let Some(kept) = app.try_state::<Counts>() else {
        return;
    };
    *moqui_lib::sync::lock(&kept.0) = counts.iter().map(|(key, count)| (key.clone(), *count)).collect();
    tell(app);
}

fn pages_base(app: &AppHandle) -> Url {
    crate::splash::base_for(app.config().build.dev_url.as_ref().filter(|_| tauri::is_dev()))
}

/// Whether the chrome may go to `url`: its own page only.
pub(crate) fn stays(url: &Url, base: &Url) -> bool {
    url.origin() == base.origin() && url.path() == "/chrome.html"
}

/// The chrome's webview in `window`, made when the window opens. Never on the main thread.
pub(crate) fn ensure(app: &AppHandle, window: &Window) -> Result<(), String> {
    let label = label_in(window.label());
    let _making = moqui_lib::sync::lock(&super::browser(app).making);
    if app.get_webview(&label).is_some() {
        return Ok(());
    }
    let base = pages_base(app);
    let width = window
        .inner_size()
        .map_err(|err| err.to_string())?
        .to_logical::<f64>(window.scale_factor().unwrap_or(1.0))
        .width;
    let builder = WebviewBuilder::new(&label, WebviewUrl::App("chrome.html".into()))
        .on_navigation(move |url| stays(url, &base))
        .web_hooks(crate::pages::hooks(app, &label))
        .on_new_window(|_, _| NewWindowResponse::Deny)
        .on_download(|_, _| false)
        .position(LogicalPosition::new(0.0, 0.0))
        .size(LogicalSize::new(width, super::STRIP_HEIGHT));
    let chrome = window.add_child(builder).map_err(|err| err.to_string())?;
    let _ = chrome.set_auto_resize(false);
    Ok(())
}

/// The chrome of `window` for a window that just opened: made off the caller's thread, then laid out.
pub(crate) fn begin(app: &AppHandle, window: &str) {
    let (app, window) = (app.clone(), window.to_string());
    tauri::async_runtime::spawn(async move {
        let Some(at) = app.get_window(&window) else { return };
        match ensure(&app, &at) {
            Ok(()) => super::relayout(&app, &window),
            Err(err) => tracing::error!("The window {window} has no tabs: {err}"),
        }
    });
}

/// The state of the chrome of `window`: the tabs, the settings, and in the main window the counts and the call.
pub(crate) fn state(app: &AppHandle, window: &str) -> Value {
    let mut state = super::state(app, window);
    let main = window == super::MAIN;
    state["counts"] = app
        .try_state::<Counts>()
        .filter(|_| main)
        .map_or(json!({}), |counts| json!(*moqui_lib::sync::lock(&counts.0)));
    state["call"] = if main {
        crate::tools::call::live_json_of(app)
    } else {
        Value::Null
    };
    state["websites"] = json!(super::websites_allowed(app));
    state["movable"] = json!(moqui_lib::sync::lock(&super::browser(app).tabs).movable(window));
    state
}

/// Tell the chrome of every window its state changed.
pub(crate) fn tell(app: &AppHandle) {
    for window in app.windows().keys() {
        if app.get_webview(&label_in(window)).is_some() {
            super::title(app, window);
        }
        if let Some(chrome) = app.get_webview(&label_in(window)) {
            let script = format!("window.browserChanged && window.browserChanged({})", state(app, window));
            let _ = chrome.eval(script);
        }
    }
}

/// [`tell`] in a moment, once for all that changes until then: what a page changes by itself (its title, its address,
/// its loading) as often as it likes.
pub(crate) fn tell_soon(app: &AppHandle) {
    if super::browser(app).telling.swap(true, Ordering::AcqRel) {
        return;
    }
    let app = app.clone();
    tauri::async_runtime::spawn(async move {
        tokio::time::sleep(TELL_AFTER).await;
        super::browser(&app).telling.store(false, Ordering::Release);
        tell(&app);
    });
}

/// Only the chrome's own page calls these: its label and its document. Answers its window's label, whose tabs the
/// command is about.
fn caller(webview: &Webview) -> Result<String, String> {
    let at_home = webview
        .url()
        .is_ok_and(|url| stays(&url, &pages_base(webview.app_handle())));
    let window = webview.window().label().to_string();
    if webview.label() == label_in(&window) && at_home {
        Ok(window)
    } else {
        Err("not the browser's chrome".to_string())
    }
}

/// The webview of tab `id`, a website of `window`.
fn site(app: &AppHandle, window: &str, id: u32) -> Result<Webview, String> {
    let here = moqui_lib::sync::lock(&super::browser(app).tabs)
        .of(window)
        .is_some_and(|tabs| tabs.tabs.iter().any(|tab| tab.id == id && tab.kind == super::Kind::Web));
    super::webview_of(app, id)
        .filter(|_| here)
        .ok_or_else(|| "No such tab".to_string())
}

#[tauri::command]
pub(crate) async fn browser_state(app: AppHandle, webview: Webview) -> Result<Value, String> {
    let window = caller(&webview)?;
    Ok(state(&app, &window))
}

/// A new tab on the app's first page.
#[tauri::command]
pub(crate) async fn browser_new_tab(app: AppHandle, webview: Webview) -> Result<(), String> {
    let window = caller(&webview)?;
    crate::pages::open(&app, &window, None)
}

/// Move a tab of this window to a new window.
#[tauri::command]
pub(crate) async fn browser_move(app: AppHandle, webview: Webview, id: u32) -> Result<(), String> {
    let window = caller(&webview)?;
    if super::window_of(&app, id) != window || super::label_of_tab(&app, id).is_none() {
        return Err("Not a tab of this window".to_string());
    }
    crate::pages::move_to_window(&app, id)
}

/// Put a tab of this window before the one at `to` (their number: after the last), in front: a tab dragged along the strip.
#[tauri::command]
pub(crate) async fn browser_place(app: AppHandle, webview: Webview, id: u32, to: usize) -> Result<(), String> {
    let window = caller(&webview)?;
    super::place(&app, &window, id, to);
    Ok(())
}

/// A new website tab on `address` (an address typed or picked), private or in the current profile.
#[tauri::command]
pub(crate) async fn browser_open(
    app: AppHandle,
    webview: Webview,
    address: String,
    private: bool,
) -> Result<u32, String> {
    let window = caller(&webview)?;
    let url = guard::address(&address).ok_or("Enter a web address, as example.com")?;
    super::open(&app, &window, &url, private)
}

#[tauri::command]
pub(crate) async fn browser_close(app: AppHandle, webview: Webview, id: u32) -> Result<(), String> {
    let window = caller(&webview)?;
    if super::window_of(&app, id) == window {
        super::close(&app, id);
    }
    Ok(())
}

/// Bring a tab in front, or Home with none.
#[tauri::command]
pub(crate) async fn browser_select(app: AppHandle, webview: Webview, id: Option<u32>) -> Result<(), String> {
    let window = caller(&webview)?;
    super::select(&app, &window, id);
    Ok(())
}

/// The tab `id` goes to `address`.
#[tauri::command]
pub(crate) async fn browser_navigate(app: AppHandle, webview: Webview, id: u32, address: String) -> Result<(), String> {
    let window = caller(&webview)?;
    let url = guard::address(&address).ok_or("Enter a web address, as example.com")?;
    if guard::tab_goes(&url, &super::node_ports(&app)) != guard::TabGoes::Here {
        return Err("A tab does not open that address".to_string());
    }
    let tab = site(&app, &window, id)?;
    tab.navigate(url).map_err(|err| err.to_string())
}

/// One of the page's actions ([`GO`]) on tab `id`.
#[tauri::command]
pub(crate) async fn browser_go(app: AppHandle, webview: Webview, id: u32, action: String) -> Result<(), String> {
    let window = caller(&webview)?;
    if !GO.contains(&action.as_str()) {
        return Err(format!("not a page action: {action}"));
    }
    let tab = site(&app, &window, id)?;
    let zoom = |change: fn(f64) -> f64| {
        let mut tabs = moqui_lib::sync::lock(&super::browser(&app).tabs);
        let Some(entry) = tabs.labelled(&super::label_of(id)) else {
            return 1.0;
        };
        entry.zoom = change(entry.zoom).clamp(0.25, 5.0);
        entry.zoom
    };
    let done = match action.as_str() {
        "back" => tab.go_back(),
        "forward" => tab.go_forward(),
        "reload" => tab.reload(),
        "stop" => tab.eval("window.stop()"),
        "print" => tab.print(),
        "zoom-in" => tab.set_zoom(zoom(|zoom| zoom * 1.1)),
        "zoom-out" => tab.set_zoom(zoom(|zoom| zoom / 1.1)),
        "zoom-reset" => tab.set_zoom(zoom(|_| 1.0)),
        // "external": the page in the system browser
        _ => {
            if let Ok(url) = tab.url() {
                crate::open_externally(&url);
            }
            Ok(())
        }
    };
    tell(&app);
    done.map_err(|err| err.to_string())
}

/// The side panel beside the tab in front, or not; with `tab` (a count's badge) the shell opens what that counts: its
/// tray's tab, or its screen. Where the window has no room for the panel a badge brings the app in front as it is: its page
/// is told of a tab only as a column, as it is told when that ends and goes back to where it was.
#[tauri::command]
pub(crate) async fn browser_panel(
    app: AppHandle,
    webview: Webview,
    on: bool,
    tab: Option<String>,
) -> Result<(), String> {
    let window = caller(&webview)?;
    if window != super::MAIN || (on && super::front_site(&app, &window).is_none()) {
        return Ok(());
    }
    let column = super::set_panel(&app, on);
    if let (true, Some(tab)) = (
        on,
        tab.filter(|tab| tab.chars().all(|c| c.is_ascii_alphanumeric() || c == '_')),
    ) {
        if !column {
            super::select(&app, super::MAIN, None);
        } else if let Some(main) = app.get_webview("main") {
            let _ = main.eval(super::tray_script(&tab));
        }
    }
    Ok(())
}

/// The chrome open over the window (its menu), or back to its strip.
#[tauri::command]
pub(crate) async fn browser_expand(app: AppHandle, webview: Webview, on: bool) -> Result<(), String> {
    let window = caller(&webview)?;
    super::set_expanded(&app, &window, on);
    Ok(())
}

/// The tab in front's page added to the bookmarks, or taken out; answers whether it is one now.
#[tauri::command]
pub(crate) async fn browser_bookmark(app: AppHandle, webview: Webview, id: u32) -> Result<bool, String> {
    caller(&webview)?;
    let tab = super::tab_of(&app, &super::label_of(id)).ok_or("No such tab")?;
    if tab.private {
        return Err("A private tab keeps no bookmarks".to_string());
    }
    let root = super::root(&app).ok_or("No config folder")?;
    Ok(store::toggle_bookmark(&root, &tab.profile, &tab.url, &tab.title))
}

#[tauri::command]
pub(crate) async fn browser_bookmarks(app: AppHandle, webview: Webview) -> Result<Value, String> {
    caller(&webview)?;
    let root = super::root(&app).ok_or("No config folder")?;
    Ok(Value::Array(store::bookmarks(&root, &super::profile(&app))))
}

#[tauri::command]
pub(crate) async fn browser_history(app: AppHandle, webview: Webview, query: Option<String>) -> Result<Value, String> {
    caller(&webview)?;
    let root = super::root(&app).ok_or("No config folder")?;
    super::keep_visits(&app);
    Ok(Value::Array(store::history(
        &root,
        &super::profile(&app),
        query.as_deref().unwrap_or(""),
        200,
    )))
}

#[tauri::command]
pub(crate) async fn browser_clear_history(app: AppHandle, webview: Webview) -> Result<(), String> {
    caller(&webview)?;
    super::clear_history(&app)
}

/// The browser's settings: websites in tabs, the app's links to them too, and the app's keys. Turned off, the websites'
/// tabs close, and the app's own stay.
#[tauri::command]
pub(crate) async fn browser_settings(app: AppHandle, webview: Webview, settings: Value) -> Result<Value, String> {
    caller(&webview)?;
    let root = super::root(&app).ok_or("No config folder")?;
    let before = store::settings(&root);
    // a key the user typed that may not be one is refused with its reason, not kept as its default
    for name in ["quickAccess", "call", "fill"] {
        if let Some(key) = settings["keys"][name].as_str() {
            crate::tools::keys::valid(key)?;
        }
    }
    let settings = store::Settings::from_json(&settings);
    let keys = &settings.keys;
    if keys.quick_access == keys.call || keys.call == keys.fill || keys.fill == keys.quick_access {
        return Err("Each of the app's keys is a key of its own".to_string());
    }
    store::save_settings(&root, &settings);
    if (&settings.keys, settings.websites) != (&before.keys, before.websites) {
        let (handle, settings) = (app.clone(), settings.clone());
        waiting(move || {
            crate::tools::keys::reregister(&handle, &settings);
            Ok(())
        })
        .await?;
    }
    if !settings.websites {
        let ids: Vec<u32> = moqui_lib::sync::lock(&super::browser(&app).tabs)
            .all()
            .filter(|(_, tab)| tab.kind == super::Kind::Web)
            .map(|(_, tab)| tab.id)
            .collect();
        for id in ids {
            super::close(&app, id);
        }
    }
    tell(&app);
    Ok(settings.to_json())
}

/// The call chip's buttons: an action of the call controls (`tools::call::ACTIONS`), or `show` (the app in front).
#[tauri::command]
pub(crate) async fn browser_call(app: AppHandle, webview: Webview, action: String) -> Result<(), String> {
    caller(&webview)?;
    match action.as_str() {
        "show" => super::show_home(&app),
        action if crate::tools::call::ACTIONS.contains(&action) => crate::tools::call::act(&app, action),
        other => return Err(format!("not a call action: {other}")),
    }
    Ok(())
}

/// Run `work` on a thread that may wait: the fill's DevTools requests wait for the page.
async fn waiting<T: Send + 'static>(work: impl FnOnce() -> Result<T, String> + Send + 'static) -> Result<T, String> {
    tauri::async_runtime::spawn_blocking(work)
        .await
        .map_err(|err| err.to_string())?
}

/// Read the tab in front for a fill (§3.6): its sign-in fields and what the host's vault has for its site.
#[tauri::command]
pub(crate) async fn browser_fill_scan(app: AppHandle, webview: Webview) -> Result<Value, String> {
    let window = caller(&webview)?;
    waiting(move || super::fill::scan(&app, &window)).await
}

/// Fill an item the picker shows into the frame the scan read.
#[tauri::command]
pub(crate) async fn browser_fill(
    app: AppHandle,
    webview: Webview,
    scan: u64,
    vault_id: String,
    item_id: String,
) -> Result<Value, String> {
    caller(&webview)?;
    waiting(move || super::fill::fill(&app, scan, &vault_id, &item_id)).await
}

/// Fill an item's one-time code.
#[tauri::command]
pub(crate) async fn browser_fill_code(
    app: AppHandle,
    webview: Webview,
    scan: u64,
    vault_id: String,
    item_id: String,
) -> Result<Value, String> {
    caller(&webview)?;
    waiting(move || super::fill::fill_code(&app, scan, &vault_id, &item_id)).await
}

/// Fill a code from one of the user's recent texts into the page's one-time-code field (§3.7).
#[tauri::command]
pub(crate) async fn browser_fill_text_code(
    app: AppHandle,
    webview: Webview,
    scan: u64,
    code: String,
) -> Result<Value, String> {
    caller(&webview)?;
    waiting(move || super::fill::fill_text_code(&app, scan, &code)).await
}

/// Add the page's site to an item, then fill it (the picker's "Add this site to the item").
#[tauri::command]
pub(crate) async fn browser_fill_add_site(
    app: AppHandle,
    webview: Webview,
    scan: u64,
    vault_id: String,
    item_id: String,
) -> Result<Value, String> {
    caller(&webview)?;
    waiting(move || super::fill::add_site_and_fill(&app, scan, &vault_id, &item_id)).await
}

/// The vault is locked: the quick viewer opens, where it unlocks.
#[tauri::command]
pub(crate) async fn browser_fill_unlock(app: AppHandle, webview: Webview) -> Result<(), String> {
    caller(&webview)?;
    crate::tools::viewer::show(&app);
    Ok(())
}

/// The fill key: when a window of the app is in front with a website, its chrome starts a fill (its key button).
pub(crate) fn fill_key(app: &AppHandle) {
    let handle = app.clone();
    // off the main thread: the window's focus is asked of it
    tauri::async_runtime::spawn(async move {
        let window = super::last_window(&handle);
        let in_front = handle
            .get_window(&window)
            .and_then(|window| window.is_focused().ok())
            .unwrap_or(false);
        if !in_front || super::front_site(&handle, &window).is_none() {
            return;
        }
        if let Some(chrome) = handle.get_webview(&label_in(&window)) {
            let _ = chrome.eval("window.browserFill && window.browserFill()");
        }
    });
}

/// Keep the tab in front (§3.10): `what` is `selection`, `article` or `link`; `to` a page (`SPACE/path`), or empty for
/// today's note.
#[tauri::command]
pub(crate) async fn browser_keep(
    app: AppHandle,
    webview: Webview,
    what: String,
    to: String,
    new_page: Option<String>,
) -> Result<Value, String> {
    let window = caller(&webview)?;
    let what = super::capture::What::parse(&what).ok_or("Keep a selection, an article or a link")?;
    waiting(move || super::capture::keep(&app, &window, what, &to, new_page.as_deref())).await
}

/// Where to keep a page: the pages changed last, or a search's.
#[tauri::command]
pub(crate) async fn browser_keep_places(app: AppHandle, webview: Webview, text: String) -> Result<Value, String> {
    caller(&webview)?;
    waiting(move || super::capture::places(&app, &text)).await
}

/// A screenshot or a PDF of the tab in front, kept in the user's Files.
#[tauri::command]
pub(crate) async fn browser_keep_file(app: AppHandle, webview: Webview, kind: String) -> Result<Value, String> {
    let window = caller(&webview)?;
    waiting(move || super::capture::to_files(&app, &window, &kind)).await
}

/// Share the tab in front to a chat room (the app's Chat, with a draft).
#[tauri::command]
pub(crate) async fn browser_share(app: AppHandle, webview: Webview) -> Result<(), String> {
    let window = caller(&webview)?;
    waiting(move || super::capture::to_chat(&app, &window)).await
}

/// Hand the tab in front to Assist as untrusted content from the web (§3.11).
#[tauri::command]
pub(crate) async fn browser_assist(app: AppHandle, webview: Webview) -> Result<(), String> {
    let window = caller(&webview)?;
    waiting(move || super::capture::to_assist(&app, &window)).await
}

/// The tab in front as the context of a new task, event or note in the app's quick create.
#[tauri::command]
pub(crate) async fn browser_quick_create(app: AppHandle, webview: Webview, kind: String) -> Result<(), String> {
    let window = caller(&webview)?;
    if !["task", "event", "note"].contains(&kind.as_str()) {
        return Err(format!("not a quick create: {kind}"));
    }
    waiting(move || super::capture::to_quick_create(&app, &window, &kind)).await
}

/// Fill an identity, a contact or a card into the form the scan read (§3.8).
#[tauri::command]
pub(crate) async fn browser_fill_profile(
    app: AppHandle,
    webview: Webview,
    scan: u64,
    vault_id: String,
    item_id: String,
) -> Result<Value, String> {
    caller(&webview)?;
    waiting(move || super::fill::fill_profile(&app, scan, &vault_id, &item_id)).await
}

/// The apps' contacts for a details form (§3.8, "Fill from a contact"): the user's own, then those `text` finds.
#[tauri::command]
pub(crate) async fn browser_fill_contacts(app: AppHandle, webview: Webview, text: String) -> Result<Value, String> {
    caller(&webview)?;
    waiting(move || super::fill::contacts(&app, &text)).await
}

/// Fill a contact of the apps (`party_id`, or the user's own details with none) into the form the scan read.
#[tauri::command]
pub(crate) async fn browser_fill_contact(
    app: AppHandle,
    webview: Webview,
    scan: u64,
    party_id: Option<String>,
) -> Result<Value, String> {
    caller(&webview)?;
    waiting(move || super::fill::fill_contact(&app, scan, party_id.as_deref())).await
}

/// Save the form's sign-in: a new item in an open vault, or a matching item's password changed (§3.6).
#[tauri::command]
pub(crate) async fn browser_fill_save(
    app: AppHandle,
    webview: Webview,
    scan: u64,
    vault_id: String,
    item_id: Option<String>,
) -> Result<Value, String> {
    caller(&webview)?;
    waiting(move || super::fill::save_sign_in(&app, scan, &vault_id, item_id.as_deref())).await
}

/// Generate a password into the form's new-password fields (§3.6).
#[tauri::command]
pub(crate) async fn browser_fill_generate(app: AppHandle, webview: Webview, scan: u64) -> Result<Value, String> {
    caller(&webview)?;
    waiting(move || super::fill::generate(&app, scan)).await
}

/// Find `text` in the tab in front (§3.1): forward or back, `next` on to the next match of the same text; the count
/// comes back through the runtime's find hook into the tab's state. An empty text clears the find.
#[tauri::command]
pub(crate) async fn browser_find(
    app: AppHandle,
    webview: Webview,
    text: String,
    forward: bool,
    next: bool,
) -> Result<(), String> {
    let window = caller(&webview)?;
    let text = crate::bridge::clip(&text, 500);
    let id = super::front_site(&app, &window).ok_or("No website is in front")?.id;
    let tab = super::webview_of(&app, id).ok_or("No such tab")?;
    super::changed(&app, &super::label_of(id), |kept| {
        let same = kept.find.as_ref().is_some_and(|find| find.text == text);
        if !same {
            kept.find = Some(super::Find {
                text: text.clone(),
                ..super::Find::default()
            });
        }
    });
    tab.with_webview(move |platform| {
        if let Some(cef) = platform.downcast_ref::<tauri_runtime_cef::Webview>() {
            cef.find(&text, forward, next);
        }
    })
    .map_err(|err| err.to_string())
}

/// End the find in the tab in front: its row closes and its selection is cleared.
#[tauri::command]
pub(crate) async fn browser_find_stop(app: AppHandle, webview: Webview) -> Result<(), String> {
    let window = caller(&webview)?;
    let Some(id) = super::front_site(&app, &window).map(|tab| tab.id) else {
        return Ok(());
    };
    super::changed(&app, &super::label_of(id), |tab| tab.find = None);
    if let Some(tab) = super::webview_of(&app, id) {
        tab.with_webview(|platform| {
            if let Some(cef) = platform.downcast_ref::<tauri_runtime_cef::Webview>() {
                cef.stop_finding();
            }
        })
        .map_err(|err| err.to_string())?;
    }
    Ok(())
}

/// The user's answer to a site's permission request: `once`, `site` or `block`.
#[tauri::command]
pub(crate) async fn browser_permission(
    app: AppHandle,
    webview: Webview,
    id: u64,
    answer: String,
) -> Result<(), String> {
    caller(&webview)?;
    super::site::answer_permission(&app, id, &answer)
}

/// The user's answer to a link of a page that opens in the app (a mail address, a number): open it, or not.
#[tauri::command]
pub(crate) async fn browser_link(app: AppHandle, webview: Webview, id: u64, open: bool) -> Result<(), String> {
    caller(&webview)?;
    super::site::answer_link(&app, id, open)
}

/// The answers kept for the sites in the profile now (the settings' "Site permissions").
#[tauri::command]
pub(crate) async fn browser_permissions(app: AppHandle, webview: Webview) -> Result<Value, String> {
    caller(&webview)?;
    let profile = super::profile(&app);
    Ok(json!({ "kept": super::site::kept(&app, &profile) }))
}

/// Forget a site's answer: it is asked again.
#[tauri::command]
pub(crate) async fn browser_permission_forget(
    app: AppHandle,
    webview: Webview,
    origin: String,
    kind: String,
) -> Result<Value, String> {
    caller(&webview)?;
    let profile = super::profile(&app);
    super::site::forget(&app, &profile, &origin, &kind)?;
    Ok(json!({ "kept": super::site::kept(&app, &profile) }))
}

/// The vault's sign-ins for a server's request for HTTP authentication (§3.6).
#[tauri::command]
pub(crate) async fn browser_auth_matches(app: AppHandle, webview: Webview, id: u64) -> Result<Value, String> {
    caller(&webview)?;
    waiting(move || super::site::auth_matches(&app, id)).await
}

/// Answer a request for HTTP authentication with a sign-in of the vault for its origin.
#[tauri::command]
pub(crate) async fn browser_auth_fill(
    app: AppHandle,
    webview: Webview,
    id: u64,
    vault_id: String,
    item_id: String,
) -> Result<(), String> {
    caller(&webview)?;
    waiting(move || super::site::auth_fill(&app, id, &vault_id, &item_id)).await
}

/// Answer a request for HTTP authentication with what the user typed, or cancel it (no username).
#[tauri::command]
pub(crate) async fn browser_auth_answer(
    app: AppHandle,
    webview: Webview,
    id: u64,
    username: Option<String>,
    password: Option<String>,
) -> Result<(), String> {
    caller(&webview)?;
    let password = zeroize::Zeroizing::new(password.unwrap_or_default());
    let typed = username.as_deref().map(|username| (username, password.as_str()));
    super::site::auth_answer(&app, id, typed)
}

/// The user's answer to a site's passkey request (§3.13): a vault to make it in, or a passkey to sign in with; none
/// cancels.
#[tauri::command]
pub(crate) async fn browser_passkey(
    app: AppHandle,
    webview: Webview,
    id: u64,
    vault_id: Option<String>,
    item_id: Option<String>,
) -> Result<(), String> {
    caller(&webview)?;
    waiting(move || super::passkey::answer(&app, id, vault_id.as_deref(), item_id.as_deref())).await
}
