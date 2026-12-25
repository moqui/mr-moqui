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

//! Web tabs in the main window (plans/archive/Autofill-Tools.md §3.1 to §3.3). The first tab is the app as it is; every
//! other is a web page in a child webview of the window (`web-<n>`), under the chrome, the app's own bundled page
//! (`splash/chrome.html`, [`chrome`]) with the tab strip and the address line. With no web tab the window is the app
//! alone, as before.
//!
//! A web tab holds content nobody chose to trust (§3.2): a profile of its own (`web-<profile>` beside the app's, a
//! direct child of the runtime's cache folder, or off the record for a private tab); the runtime's `web_content`
//! (no initialization script, no IPC in any frame, none of the app's schemes, no drag-drop bridge, certificate errors
//! cancel); every request past [`guard::request_allowed`] (none of the app's `*.localhost` names, none of
//! the node's ports on this computer); its permissions asked per site in the chrome ([`site`]); its new windows tabs. Its label is in no
//! capability. Where Chromium runs without its sandbox, or the user turned them off, there are no web tabs and links go
//! to the system browser.
//!
//! While a web tab is in front, the app's own webview is covered by it, or shown as a column at the right (the side
//! panel, D3): the same page, so the same session, call and crypto device. The shell hears it is a column
//! (`moqui-browse`) and opens its tray.

pub(crate) mod capture;
pub(crate) mod chrome;
pub(crate) mod fill;
pub(crate) mod guard;
pub(crate) mod passkey;
pub(crate) mod site;
pub(crate) mod store;

use std::path::PathBuf;
use std::sync::atomic::AtomicBool;
use std::sync::Mutex;
use std::time::Duration;

use serde_json::{json, Value};
use tauri::webview::{DownloadEvent, NewWindowResponse};
use tauri::{AppHandle, LogicalPosition, LogicalSize, Manager, Rect, Url, Webview, WebviewBuilder, WebviewUrl};
use tauri_runtime_cef::{FrameEvent, FrameEventKind, WebviewBuilderCefExt};

/// The chrome's height, in logical pixels: the tab strip and the address line.
pub(crate) const CHROME_HEIGHT: f64 = 76.0;
/// The side panel's width.
pub(crate) const PANEL_WIDTH: f64 = 400.0;
/// The narrowest page beside the panel: narrower, the panel is not shown.
pub(crate) const PAGE_MIN_WIDTH: f64 = 480.0;
/// The most web tabs at once.
pub(crate) const TABS_MAX: usize = 40;

/// How long the visits of the tabs wait for their history file, so a page that changes its title or address often
/// writes it once.
const VISITS_AFTER: Duration = Duration::from_secs(2);

/// A rectangle of the window, in logical pixels.
#[derive(Debug, Clone, Copy, PartialEq)]
pub(crate) struct Area {
    pub(crate) x: f64,
    pub(crate) y: f64,
    pub(crate) width: f64,
    pub(crate) height: f64,
}

/// Where each webview of the main window goes.
#[derive(Debug, Clone, Copy, PartialEq)]
pub(crate) struct Layout {
    /// The chrome, when there are web tabs or its menu is open.
    pub(crate) chrome: Option<Area>,
    /// The app's own webview: the whole window, the area under the chrome, or the side panel's column.
    pub(crate) app: Area,
    /// The web tab in front, when one is.
    pub(crate) page: Option<Area>,
    /// Whether the app's webview is the side panel now.
    pub(crate) column: bool,
}

/// The window's layout for its size, whether it has web tabs, whether one is in front, whether the side panel is
/// asked for, and whether the chrome is open over the window (its menu: a new tab, history, bookmarks, settings), when
/// the page is hidden under it. Under a web tab in front the app's webview is covered (the same area, below it),
/// never hidden: a hidden page's timers slow to once a second (§9 item 6).
pub(crate) fn layout(width: f64, height: f64, tabs: bool, page_front: bool, panel: bool, expanded: bool) -> Layout {
    let mut placed = placed(width, height, tabs, page_front, panel);
    if expanded {
        placed.chrome = Some(Area {
            x: 0.0,
            y: 0.0,
            width,
            height,
        });
        placed.page = None;
    }
    placed
}

fn placed(width: f64, height: f64, tabs: bool, page_front: bool, panel: bool) -> Layout {
    let whole = Area {
        x: 0.0,
        y: 0.0,
        width,
        height,
    };
    if !tabs {
        return Layout {
            chrome: None,
            app: whole,
            page: None,
            column: false,
        };
    }
    let content = Area {
        x: 0.0,
        y: CHROME_HEIGHT,
        width,
        height: (height - CHROME_HEIGHT).max(0.0),
    };
    let chrome = Some(Area {
        height: CHROME_HEIGHT.min(height),
        ..whole
    });
    if !page_front {
        return Layout {
            chrome,
            app: content,
            page: None,
            column: false,
        };
    }
    if panel && width >= PANEL_WIDTH + PAGE_MIN_WIDTH {
        return Layout {
            chrome,
            app: Area {
                x: width - PANEL_WIDTH,
                width: PANEL_WIDTH,
                ..content
            },
            page: Some(Area {
                width: width - PANEL_WIDTH,
                ..content
            }),
            column: true,
        };
    }
    Layout {
        chrome,
        app: content,
        page: Some(content),
        column: false,
    }
}

/// A web tab.
#[derive(Debug, Clone)]
pub(crate) struct Tab {
    pub(crate) id: u32,
    pub(crate) label: String,
    pub(crate) url: String,
    pub(crate) title: String,
    pub(crate) private: bool,
    pub(crate) profile: String,
    pub(crate) loading: bool,
    pub(crate) failed: Option<String>,
    pub(crate) zoom: f64,
    /// What the page asked for and was refused (camera, location, …), for the chrome to say.
    pub(crate) refused: Vec<String>,
    /// A find in the page, while its row is open.
    pub(crate) find: Option<Find>,
}

/// A find in a tab's page: what is looked for, and Chromium's count so far.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub(crate) struct Find {
    pub(crate) text: String,
    pub(crate) count: i32,
    pub(crate) active: i32,
}

impl Tab {
    fn to_json(&self) -> Value {
        let find = self
            .find
            .as_ref()
            .map(|find| json!({ "text": find.text, "count": find.count, "active": find.active }));
        json!({ "id": self.id, "url": self.url, "title": self.title, "private": self.private, "loading": self.loading,
                "failed": self.failed, "zoom": self.zoom, "refused": self.refused, "find": find })
    }
}

/// The main window's web tabs.
#[derive(Default)]
pub(crate) struct Tabs {
    next: u32,
    pub(crate) tabs: Vec<Tab>,
    /// The tab in front: none for the app.
    pub(crate) front: Option<u32>,
    /// Whether the side panel is asked for while a web tab is in front.
    pub(crate) panel: bool,
    /// Whether the chrome is open over the window (its menu).
    pub(crate) expanded: bool,
    /// Whether the app's webview was told it is a column, and which tray tab it was opened on.
    column_told: bool,
}

#[derive(Default)]
pub(crate) struct Browser {
    pub(crate) tabs: Mutex<Tabs>,
    /// The chrome is about to be told ([`chrome::tell_soon`]).
    telling: AtomicBool,
    /// The visits not in their history file yet ([`record`]).
    visits: Mutex<Vec<store::Visit>>,
    /// Held while the history files are written or cleared.
    history: Mutex<()>,
}

/// The tab label of web tab `id`.
pub(crate) fn label_of(id: u32) -> String {
    format!("web-{id}")
}

pub(crate) fn browser(app: &AppHandle) -> &Browser {
    app.state::<Browser>().inner()
}

/// The address of the web tab in front, as its frame events last told it (never a webview's getter, which waits on
/// the main thread): the quick viewer lists the items for its site first (plans/archive/Autofill-Tools.md §3.7).
pub(crate) fn front_url(app: &AppHandle) -> Option<String> {
    let tabs = moqui_lib::sync::lock(&browser(app).tabs);
    let front = tabs.front?;
    tabs.tabs
        .iter()
        .find(|tab| tab.id == front && !tab.url.is_empty())
        .map(|tab| tab.url.clone())
}

/// The browser's folder under the app's config folder.
pub(crate) fn root(app: &AppHandle) -> Option<PathBuf> {
    app.path().app_config_dir().ok().map(|config| store::root(&config))
}

/// The web profile now: the client's current account's, or the node's.
pub(crate) fn profile(app: &AppHandle) -> String {
    if let Some(client) = app.try_state::<crate::client::Client>() {
        if let Some((account, _)) = client.core.current() {
            return account.id;
        }
    }
    "node".to_string()
}

/// The ports of this computer the app's node listens on now, which a web tab may not reach: every TCP port of the node
/// in process that a person turned on (Services and ports), and the sidecar's web address. A sidecar says no other port,
/// and no node says those of the database it runs, so those are not among them.
pub(crate) fn node_ports(app: &AppHandle) -> Vec<u16> {
    let mut ports = crate::node::listening();
    ports.extend(
        crate::node_origin(app)
            .filter(|origin| origin.scheme() == "http")
            .and_then(|origin| origin.port()),
    );
    ports
}

/// Whether this run has web tabs: Chromium's sandbox is on and the user has not turned them off.
pub(crate) fn tabs_allowed(app: &AppHandle) -> bool {
    crate::os::sandbox::web_tabs_allowed() && !root(app).is_some_and(|root| store::settings(&root).tabs_off)
}

/// A way into the tab menu before the first tab exists. Links go to the system browser by default,
/// and the switch to open them here is itself in this menu.
pub(crate) fn show_menu(app: &AppHandle) {
    crate::show_main(app);
    let app = app.clone();
    tauri::async_runtime::spawn(async move {
        let Some(window) = app.get_window("main") else { return };
        if let Some(client) = app.try_state::<crate::client::Client>() {
            if client.core.current().is_none() {
                crate::backup::notify(&app, "Web tabs", Some("Sign in to an account first."));
                return;
            }
        } else if !app
            .get_webview("main")
            .and_then(|view| view.url().ok())
            .is_some_and(|page| crate::node_origin(&app).is_some_and(|node| page.origin() == node.origin()))
        {
            crate::backup::notify(&app, "Web tabs", Some("Wait for the node to start."));
            return;
        }
        if let Err(err) = chrome::ensure(&app, &window) {
            tracing::warn!("Could not open Web tabs: {err}");
            return;
        }
        set_expanded(&app, true);
        if let Some(menu) = app.get_webview(chrome::CHROME) {
            let _ = menu.set_focus();
        }
    });
}

/// Where a link from one of the app's pages to the web goes: a web tab, or the system browser by the user's setting
/// or where there are no tabs. `mailto:`, `tel:` and `sip:` go to their OS handler as before.
pub(crate) fn open_link(app: &AppHandle, url: &Url) {
    let to_tab = matches!(url.scheme(), "http" | "https")
        && tabs_allowed(app)
        && root(app).is_none_or(|root| store::settings(&root).links_in_tabs);
    if !to_tab {
        crate::open_externally(url);
        return;
    }
    // off the main thread: a webview is made there, and the caller (a navigation's answer) may be on it
    let handle = app.clone();
    let url = url.clone();
    tauri::async_runtime::spawn(async move {
        crate::show_main(&handle);
        if let Err(err) = open(&handle, &url, false) {
            tracing::warn!("The link did not open in a tab ({err}): the system browser");
            crate::open_externally(&url);
        }
    });
}

/// Open `url` in a new web tab in front, private (off the record) or in the current profile. Never on the main
/// thread: making the webview waits for it.
pub(crate) fn open(app: &AppHandle, url: &Url, private: bool) -> Result<u32, String> {
    if !tabs_allowed(app) {
        return Err("Web tabs are off in this app".to_string());
    }
    if guard::tab_goes(url, &node_ports(app)) != guard::TabGoes::Here {
        return Err(match url.scheme() {
            "http" | "https" => "A web tab does not open the app's own pages".to_string(),
            scheme => format!("A web tab does not open {scheme}: addresses"),
        });
    }
    let window = app.get_window("main").ok_or("No main window")?;
    let (id, profile) = {
        let mut tabs = moqui_lib::sync::lock(&browser(app).tabs);
        if tabs.tabs.len() >= TABS_MAX {
            return Err(format!("At most {TABS_MAX} tabs are open at once"));
        }
        tabs.next += 1;
        (tabs.next, profile(app))
    };
    chrome::ensure(app, &window)?;
    let label = label_of(id);
    let size = window
        .inner_size()
        .map_err(|err| err.to_string())?
        .to_logical::<f64>(window.scale_factor().unwrap_or(1.0));
    let builder = tab_builder(app, &label, url, private, &profile)
        .position(LogicalPosition::new(0.0, CHROME_HEIGHT))
        .size(LogicalSize::new(size.width, (size.height - CHROME_HEIGHT).max(1.0)));
    let webview = window.add_child(builder).map_err(|err| err.to_string())?;
    let _ = webview.set_auto_resize(false);
    if !private {
        // the grants the user forgot since a tab of the profile was last open are taken back in it
        site::profile_opened(app, &webview, &profile);
    }
    // the vault as the tab's passkey provider (§3.13), off this thread: it waits on the tab's DevTools
    let installing = app.clone();
    std::thread::spawn(move || passkey::install(&installing, id));
    {
        let mut tabs = moqui_lib::sync::lock(&browser(app).tabs);
        tabs.tabs.push(Tab {
            id,
            label,
            url: url.to_string(),
            title: url.host_str().unwrap_or("").to_string(),
            private,
            profile,
            loading: true,
            failed: None,
            zoom: 1.0,
            refused: Vec::new(),
            find: None,
        });
        tabs.front = Some(id);
        tabs.expanded = false;
    }
    relayout(app);
    Ok(id)
}

/// The builder of a web tab's webview (§3.2).
fn tab_builder(
    app: &AppHandle,
    label: &str,
    url: &Url,
    private: bool,
    profile: &str,
) -> WebviewBuilder<tauri::DynRuntime> {
    let requesting = app.clone();
    let navigating = app.clone();
    let opening = app.clone();
    let titles = app.clone();
    let frames = app.clone();
    let tab_label = label.to_string();
    let frame_label = label.to_string();
    let navigating_label = label.to_string();
    let builder = WebviewBuilder::new(label, WebviewUrl::External(url.clone()))
        .web_content()
        .request_filter(move |url| guard::request_allowed(url, &node_ports(&requesting)))
        .devtools(false)
        .on_navigation(move |url| match guard::tab_goes(url, &node_ports(&navigating)) {
            guard::TabGoes::Here => true,
            guard::TabGoes::App => {
                site::link_asked(
                    &navigating,
                    &navigating_label,
                    url,
                    tauri_runtime_cef::by_user_gesture(),
                );
                false
            }
            guard::TabGoes::Nowhere => {
                tracing::info!("A web tab does not go to a {}: URL", url.scheme());
                false
            }
        })
        // a new window a page asks for is a tab of the same kind, when the user did something in the page for it
        .on_new_window(move |url, _features| {
            let handle = opening.clone();
            let by_user = tauri_runtime_cef::by_user_gesture();
            if guard::tab_goes(&url, &[]) == guard::TabGoes::App {
                site::link_asked(&handle, &tab_label, &url, by_user);
                return NewWindowResponse::Deny;
            }
            if !by_user {
                site::note(&handle, &tab_label, "a new window");
                return NewWindowResponse::Deny;
            }
            let private = tab_of(&handle, &tab_label).is_some_and(|tab| tab.private);
            tauri::async_runtime::spawn(async move {
                if let Err(err) = open(&handle, &url, private) {
                    tracing::info!("A page's new window did not open as a tab: {err}");
                }
            });
            NewWindowResponse::Deny
        })
        .on_download(on_download)
        // keys before the page, a find's results, permission requests by their site, HTTP authentication (§3.1)
        .web_hooks(site::hooks(app, label))
        .on_document_title_changed(move |webview, title| {
            changed(&titles, webview.label(), |tab| {
                tab.title = crate::bridge::clip(&title, 300)
            });
            record(&titles, webview.label());
        })
        .on_frame_event(move |event| on_frame(&frames, &frame_label, event));
    if private {
        builder.incognito(true)
    } else {
        builder.data_directory(PathBuf::from(guard::profile_dir(profile)))
    }
}

/// A main-frame event of web tab `label`: its address, its loading, a page that did not open.
fn on_frame(app: &AppHandle, label: &str, event: FrameEvent) {
    if !event.is_main {
        return;
    }
    match event.kind {
        FrameEventKind::AddressChanged { url } => changed(app, label, |tab| tab.url = url.to_string()),
        FrameEventKind::LoadingStateChanged { is_loading } => changed(app, label, |tab| tab.loading = is_loading),
        FrameEventKind::DocumentCommitted { url } => {
            changed(app, label, |tab| {
                tab.url = url.to_string();
                tab.failed = None;
                tab.refused.clear();
                tab.find = None;
            });
            // what waited for another site goes, and a grant given once for it is taken back
            site::tab_moved(app, label, Some(&url.origin().ascii_serialization()));
            if let Some(tab) = tab_of(app, label) {
                passkey::tab_moved(app, tab.id);
            }
            record(app, label);
        }
        // CEF 154 fails an HTTP authentication at once, never asking the app (plans/archive/Autofill-Tools.md §9 item 16), so
        // a site that asks for a sign-in lands here too
        FrameEventKind::NavigationFailed { url } => changed(app, label, |tab| {
            tab.failed = Some(format!(
                "{} did not open: there is no connection to it, its certificate is not valid, or it asks for a sign-in \
                 the app cannot answer yet (Open in the system browser).",
                url.host_str().unwrap_or("The page")
            ))
        }),
        FrameEventKind::RendererTerminated => changed(app, label, |tab| {
            tab.failed = Some("The page stopped working: reload it.".to_string())
        }),
        _ => {}
    }
}

/// A web tab's history entry: its page now, in its profile, unless it is private; written in a moment
/// ([`keep_visits`]).
fn record(app: &AppHandle, label: &str) {
    let Some(tab) = tab_of(app, label).filter(|tab| !tab.private && tab.url.starts_with("http")) else {
        return;
    };
    let first = {
        let mut visits = moqui_lib::sync::lock(&browser(app).visits);
        let first = visits.is_empty();
        store::note_visit(
            &mut visits,
            store::Visit {
                tab: tab.label,
                profile: tab.profile,
                url: tab.url,
                title: tab.title,
                at: moqui_client::vault::now_ms() as u64,
            },
        );
        first
    };
    if first {
        let app = app.clone();
        tauri::async_runtime::spawn(async move {
            tokio::time::sleep(VISITS_AFTER).await;
            keep_visits(&app);
        });
    }
}

/// Write the visits that wait to their history files: a moment after the first, before the history is read, and when
/// the app quits.
pub(crate) fn keep_visits(app: &AppHandle) {
    let _writing = moqui_lib::sync::lock(&browser(app).history);
    let visits = std::mem::take(&mut *moqui_lib::sync::lock(&browser(app).visits));
    if let Some(root) = root(app).filter(|_| !visits.is_empty()) {
        store::record_visits(&root, visits);
    }
}

/// Clear the history of the profile now, what waits for its file too.
pub(crate) fn clear_history(app: &AppHandle) -> Result<(), String> {
    let root = root(app).ok_or("No config folder")?;
    let profile = profile(app);
    let _writing = moqui_lib::sync::lock(&browser(app).history);
    moqui_lib::sync::lock(&browser(app).visits).retain(|visit| visit.profile != profile);
    store::clear_history(&root, &profile);
    Ok(())
}

/// A web tab's downloads: Chromium's save dialog, and a notification when one is saved, as the app's pages have.
fn on_download(webview: Webview, event: DownloadEvent<'_>) -> bool {
    match event {
        DownloadEvent::Requested { url, .. } => {
            matches!(url.scheme(), "http" | "https" | "blob" | "data") && request_allowed_here(&webview, &url)
        }
        event => crate::bridge::on_download(webview, event),
    }
}

fn request_allowed_here(webview: &Webview, url: &Url) -> bool {
    guard::request_allowed(url, &node_ports(webview.app_handle()))
}

/// The tab of `label`, as it is now.
pub(crate) fn tab_of(app: &AppHandle, label: &str) -> Option<Tab> {
    moqui_lib::sync::lock(&browser(app).tabs)
        .tabs
        .iter()
        .find(|tab| tab.label == label)
        .cloned()
}

/// Change the tab of `label`, then tell the chrome in a moment.
fn changed(app: &AppHandle, label: &str, change: impl FnOnce(&mut Tab)) {
    {
        let mut tabs = moqui_lib::sync::lock(&browser(app).tabs);
        let Some(tab) = tabs.tabs.iter_mut().find(|tab| tab.label == label) else {
            return;
        };
        change(tab);
    }
    chrome::tell_soon(app);
}

/// The webview of web tab `id`.
pub(crate) fn webview_of(app: &AppHandle, id: u32) -> Option<Webview> {
    app.get_webview(&label_of(id))
}

/// Close web tab `id`; the tab before it comes in front, or the app when it was the last.
pub(crate) fn close(app: &AppHandle, id: u32) {
    // what waited for the tab goes, and a grant given once is taken back while its webview is still there
    site::tab_moved(app, &label_of(id), None);
    passkey::tab_closed(app, id);
    if let Some(webview) = webview_of(app, id) {
        let _ = webview.close();
    }
    {
        let mut tabs = moqui_lib::sync::lock(&browser(app).tabs);
        let at = tabs.tabs.iter().position(|tab| tab.id == id);
        if let Some(at) = at {
            tabs.tabs.remove(at);
            if tabs.front == Some(id) {
                tabs.front = at
                    .checked_sub(1)
                    .and_then(|before| tabs.tabs.get(before))
                    .or_else(|| tabs.tabs.first())
                    .map(|tab| tab.id);
            }
        }
    }
    relayout(app);
}

/// Close the web tabs of `profile` (an account signed out or switched away from), or of every account (`None`); the
/// node's stay. Off the caller's thread: a close lays the window out again, which asks the window.
pub(crate) fn close_profile_tabs(app: &AppHandle, profile: Option<&str>) {
    let ids: Vec<u32> = moqui_lib::sync::lock(&browser(app).tabs)
        .tabs
        .iter()
        .filter(|tab| match profile {
            Some(profile) => tab.profile == profile,
            None => tab.profile != "node",
        })
        .map(|tab| tab.id)
        .collect();
    // The menu can be open on this account's bookmarks and history even before its first tab.
    if ids.is_empty() && !moqui_lib::sync::lock(&browser(app).tabs).expanded {
        return;
    }
    let handle = app.clone();
    tauri::async_runtime::spawn(async move {
        set_expanded(&handle, false);
        for id in ids {
            close(&handle, id);
        }
    });
}

/// A tray command or a seal prompt needs the app's page in front of a web tab or its menu.
/// The caller may be on the main thread, where we cannot lay out the window.
pub(crate) fn show_app_page(app: &AppHandle) {
    if app.get_webview(chrome::CHROME).is_some() {
        let app = app.clone();
        tauri::async_runtime::spawn(async move { select(&app, None) });
    }
}

/// Bring web tab `id` in front, or the app with none.
pub(crate) fn select(app: &AppHandle, id: Option<u32>) {
    {
        let mut tabs = moqui_lib::sync::lock(&browser(app).tabs);
        if id.is_some_and(|id| !tabs.tabs.iter().any(|tab| tab.id == id)) {
            return;
        }
        tabs.front = id;
        tabs.expanded = false;
    }
    relayout(app);
}

/// Open the chrome over the window (its menu), or put it back.
pub(crate) fn set_expanded(app: &AppHandle, on: bool) {
    moqui_lib::sync::lock(&browser(app).tabs).expanded = on;
    relayout(app);
}

/// Ask for the side panel beside a web tab, or not. Answers whether the app is laid out as that column now: a window
/// without room for it ([`PAGE_MIN_WIDTH`]) shows the page alone.
pub(crate) fn set_panel(app: &AppHandle, on: bool) -> bool {
    moqui_lib::sync::lock(&browser(app).tabs).panel = on;
    relayout(app);
    moqui_lib::sync::lock(&browser(app).tabs).column_told
}

fn rect(area: Area) -> Rect {
    Rect {
        position: LogicalPosition::new(area.x, area.y).into(),
        size: LogicalSize::new(area.width.max(1.0), area.height.max(1.0)).into(),
    }
}

/// Put each webview of the main window where the layout says, show the tab in front and hide the others, and tell
/// the app's page and the chrome. Not on the main thread: it asks the window its size.
pub(crate) fn relayout(app: &AppHandle) {
    let Some(window) = app.get_window("main") else {
        return;
    };
    let scale = window.scale_factor().unwrap_or(1.0);
    let Ok(size) = window.inner_size().map(|size| size.to_logical::<f64>(scale)) else {
        return;
    };
    let (ids, front, panel, expanded, told) = {
        let tabs = moqui_lib::sync::lock(&browser(app).tabs);
        (
            tabs.tabs.iter().map(|tab| tab.id).collect::<Vec<_>>(),
            tabs.front,
            tabs.panel,
            tabs.expanded,
            tabs.column_told,
        )
    };
    let placed = layout(
        size.width,
        size.height,
        !ids.is_empty(),
        front.is_some(),
        panel,
        expanded,
    );
    if let Some(main) = app.get_webview("main") {
        let _ = main.set_auto_resize(ids.is_empty());
        let _ = main.set_bounds(rect(placed.app));
    }
    match (placed.chrome, app.get_webview(chrome::CHROME)) {
        (Some(area), Some(chrome)) => {
            let _ = chrome.set_bounds(rect(area));
            let _ = chrome.show();
        }
        (None, Some(chrome)) => {
            let _ = chrome.hide();
        }
        _ => {}
    }
    for id in ids {
        let Some(webview) = webview_of(app, id) else {
            continue;
        };
        match placed.page.filter(|_| front == Some(id)) {
            Some(area) => {
                let _ = webview.set_bounds(rect(area));
                let _ = webview.show();
            }
            None => {
                let _ = webview.hide();
            }
        }
    }
    if placed.column != told {
        moqui_lib::sync::lock(&browser(app).tabs).column_told = placed.column;
        tell_column(app, placed.column);
    }
    chrome::tell(app);
}

/// What the app's page runs when it becomes the side panel or the whole window again (`moqui-browse`, handled by the
/// shell: its tray opens, and closes again after).
pub(crate) fn column_script(column: bool) -> String {
    format!("window.dispatchEvent(new CustomEvent(\"moqui-browse\", {{ detail: {{ column: {column} }} }}))")
}

/// What the app's page runs to open its tray on `tab` while it is the side panel (a count's badge in the chrome).
pub(crate) fn tray_script(tab: &str) -> String {
    format!(
        "window.dispatchEvent(new CustomEvent(\"moqui-browse\", {{ detail: {{ column: true, tab: {} }} }}))",
        json!(tab)
    )
}

fn tell_column(app: &AppHandle, column: bool) {
    if let Some(main) = app.get_webview("main") {
        let _ = main.eval(column_script(column));
    }
}

/// The browser's state for the chrome.
pub(crate) fn state(app: &AppHandle) -> Value {
    let (tabs, front, panel) = {
        let tabs = moqui_lib::sync::lock(&browser(app).tabs);
        (
            tabs.tabs.iter().map(Tab::to_json).collect::<Vec<_>>(),
            tabs.front,
            tabs.panel,
        )
    };
    let settings = root(app).map(|root| store::settings(&root)).unwrap_or_default();
    let expanded = moqui_lib::sync::lock(&browser(app).tabs).expanded;
    // what the tab in front asks of the user: a permission, a sign-in (§3.1)
    let mut asks = front.map_or_else(
        || json!({ "permissions": [], "auths": [] }),
        |id| site::state_of(app, &label_of(id)),
    );
    asks["passkeys"] = json!(front.map(|id| passkey::state_of(app, id)).unwrap_or_default());
    json!({ "tabs": tabs, "front": front, "panel": panel, "expanded": expanded, "settings": settings.to_json(),
            "chromium": tauri_runtime_cef::chromium_version(), "asks": asks, "sandboxed": crate::os::sandbox::web_tabs_allowed() })
}

#[cfg(test)]
mod tests;
