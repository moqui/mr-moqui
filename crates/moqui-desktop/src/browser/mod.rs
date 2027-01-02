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

//! The tabs of the app's windows (plans/archive/Autofill-Tools.md §3.1 to §3.3). Every window has the tab strip, always
//! there, in the chrome: the app's own bundled page (`splash/chrome.html`, [`chrome`]). The first tab of the main window is
//! Home, the window's own webview; every other tab is a child webview of its window: a page of the app, or a website
//! (`web-<n>`), over which the chrome has an address line too ([`Kind`], [`layout`]).
//!
//! A web tab, a website's, holds content nobody chose to trust (§3.2): a profile of its own (`web-<profile>` beside the app's, a
//! direct child of the runtime's cache folder, or off the record for a private tab); the runtime's `web_content`
//! (no initialization script, no IPC in any frame, none of the app's schemes, no drag-drop bridge, certificate errors
//! cancel); every request past [`guard::request_allowed`] (none of the app's `*.localhost` names, none of
//! the node's ports on this computer); its permissions asked per site in the chrome ([`site`]); its new windows tabs. Its label is in no
//! capability. There are web tabs once the user turns websites on, and never where Chromium runs without its sandbox;
//! else links go to the system browser. The tabs of the app's own pages are always there.
//!
//! While a tab is in front, Home is covered by it, or beside a website shown as a column at the right (the side
//! panel, D3): the same page, so the same session, call and crypto device. The shell hears it is a column
//! (`moqui-browse`) and opens its tray.

pub(crate) mod capture;
pub(crate) mod chrome;
pub(crate) mod fill;
pub(crate) mod guard;
pub(crate) mod keys;
pub(crate) mod passkey;
pub(crate) mod site;
pub(crate) mod store;

use std::collections::BTreeMap;
use std::path::PathBuf;
use std::sync::atomic::AtomicBool;
use std::sync::Mutex;
use std::time::Duration;

use serde_json::{json, Value};
use tauri::webview::{DownloadEvent, NewWindowResponse};
use tauri::{AppHandle, LogicalPosition, LogicalSize, Manager, Rect, Url, Webview, WebviewBuilder, WebviewUrl};
use tauri_runtime_cef::{FrameEvent, FrameEventKind, WebviewBuilderCefExt};

/// The main window, whose own webview is Home.
pub(crate) const MAIN: &str = "main";
/// The tab strip's height, in logical pixels: the chrome over a page of the app.
pub(crate) const STRIP_HEIGHT: f64 = 36.0;
/// The chrome's height over a website: the tab strip and the address line.
pub(crate) const CHROME_HEIGHT: f64 = 76.0;
/// The side panel's width.
pub(crate) const PANEL_WIDTH: f64 = 400.0;
/// The narrowest page beside the panel: narrower, the panel is not shown.
pub(crate) const PAGE_MIN_WIDTH: f64 = 480.0;
/// The most tabs at once, in all the windows.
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

/// What a tab shows.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum Kind {
    /// A page of the app: the node's, or a client's server's.
    Page,
    /// A website.
    Web,
}

/// Where each webview of a window goes.
#[derive(Debug, Clone, Copy, PartialEq)]
pub(crate) struct Layout {
    /// The chrome: the tab strip, with the address line under it over a website, or the whole window for its menu.
    pub(crate) chrome: Area,
    /// Home, the main window's own webview: the area under the chrome, or the side panel's column.
    pub(crate) app: Area,
    /// The tab in front, when it is not Home.
    pub(crate) page: Option<Area>,
    /// Whether Home is the side panel now.
    pub(crate) column: bool,
}

/// A window's layout for its size, the kind of the tab in front (none for Home), whether the side panel is asked for
/// beside a website, and whether the chrome is open over the window (its menu), when the page is hidden under it. Under
/// a tab in front Home is covered (the same area, below it), never hidden: a hidden page's timers slow to once a second
/// (§9 item 6).
pub(crate) fn layout(width: f64, height: f64, front: Option<Kind>, panel: bool, expanded: bool) -> Layout {
    let whole = Area {
        x: 0.0,
        y: 0.0,
        width,
        height,
    };
    let top = if front == Some(Kind::Web) {
        CHROME_HEIGHT
    } else {
        STRIP_HEIGHT
    };
    let content = Area {
        y: top,
        height: (height - top).max(0.0),
        ..whole
    };
    let column = panel && front == Some(Kind::Web) && width >= PANEL_WIDTH + PAGE_MIN_WIDTH;
    let (app, page) = if column {
        let app = Area {
            x: width - PANEL_WIDTH,
            width: PANEL_WIDTH,
            ..content
        };
        let page = Area {
            width: width - PANEL_WIDTH,
            ..content
        };
        (app, page)
    } else {
        (content, content)
    };
    Layout {
        chrome: if expanded {
            whole
        } else {
            Area {
                height: top.min(height),
                ..whole
            }
        },
        app,
        page: (front.is_some() && !expanded).then_some(page),
        column,
    }
}

/// A tab.
#[derive(Debug, Clone)]
pub(crate) struct Tab {
    pub(crate) id: u32,
    pub(crate) kind: Kind,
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
        let kind = match self.kind {
            Kind::Page => "page",
            Kind::Web => "web",
        };
        json!({ "id": self.id, "kind": kind, "url": self.url, "title": self.title, "private": self.private, "loading": self.loading,
                "failed": self.failed, "zoom": self.zoom, "refused": self.refused, "find": find })
    }
}

/// A window's tabs.
#[derive(Debug, Default)]
pub(crate) struct Tabs {
    pub(crate) tabs: Vec<Tab>,
    /// The tab in front: none for Home, which only the main window has.
    pub(crate) front: Option<u32>,
    /// Whether the side panel is asked for while a website is in front (the main window's).
    pub(crate) panel: bool,
    /// Whether the chrome is open over the window (its menu).
    pub(crate) expanded: bool,
    /// Whether the app's webview was told it is a column, and which tray tab it was opened on.
    column_told: bool,
    /// The title the window was last given ([`title`]).
    titled: String,
}

impl Tabs {
    /// The tab in front, when it is not Home.
    pub(crate) fn in_front(&self) -> Option<&Tab> {
        self.tabs.iter().find(|tab| Some(tab.id) == self.front)
    }

    /// Put tab `id` before the one at `to`, counted as they are now (their number: after the last). Home stays first.
    pub(crate) fn place(&mut self, id: u32, to: usize) {
        let Some(at) = self.tabs.iter().position(|tab| tab.id == id) else {
            return;
        };
        let tab = self.tabs.remove(at);
        let to = if to > at { to - 1 } else { to };
        self.tabs.insert(to.min(self.tabs.len()), tab);
    }

    /// Put the tab in front one place to the right (`next`) or the left; at an end, and for Home, nothing moves.
    pub(crate) fn shift(&mut self, next: bool) {
        let Some(id) = self.front else { return };
        let Some(at) = self.tabs.iter().position(|tab| tab.id == id) else {
            return;
        };
        self.place(id, if next { at + 2 } else { at.saturating_sub(1) });
    }

    /// Take tab `id` out; one that was in front leaves its place to the tab before it, else the next one, else Home.
    pub(crate) fn remove(&mut self, id: u32) {
        let Some(at) = self.tabs.iter().position(|tab| tab.id == id) else {
            return;
        };
        self.tabs.remove(at);
        if self.front == Some(id) {
            self.front = at
                .checked_sub(1)
                .and_then(|before| self.tabs.get(before))
                .or_else(|| self.tabs.first())
                .map(|tab| tab.id);
        }
    }
}

/// The tabs of every window, by its label. A tab's id is its own in the whole app.
#[derive(Debug, Default)]
pub(crate) struct Windows {
    next: u32,
    windows: BTreeMap<String, Tabs>,
}

impl Windows {
    /// Tab `id` goes from its window to `to`, in front there. A window's only tab stays: it has a window of its own.
    pub(crate) fn transfer(&mut self, id: u32, to: &str) -> bool {
        let Some(from) = self.window_of(id).filter(|from| self.movable(from)) else {
            return false;
        };
        let tabs = self.of_mut(&from);
        let Some(tab) = tabs.tabs.iter().find(|tab| tab.id == id).cloned() else {
            return false;
        };
        tabs.remove(id);
        let tabs = self.of_mut(to);
        tabs.front = Some(id);
        tabs.tabs.push(tab);
        true
    }

    /// Whether a tab of `window` can go to a window of its own: Home stays in the main one, and another window's only
    /// tab has it already.
    pub(crate) fn movable(&self, window: &str) -> bool {
        self.of(window)
            .is_some_and(|tabs| tabs.tabs.len() > usize::from(window != MAIN))
    }

    pub(crate) fn next_id(&mut self) -> u32 {
        self.next += 1;
        self.next
    }

    pub(crate) fn of(&self, window: &str) -> Option<&Tabs> {
        self.windows.get(window)
    }

    pub(crate) fn of_mut(&mut self, window: &str) -> &mut Tabs {
        self.windows.entry(window.to_string()).or_default()
    }

    /// Every tab with its window's label.
    pub(crate) fn all(&self) -> impl Iterator<Item = (&str, &Tab)> {
        self.windows
            .iter()
            .flat_map(|(window, tabs)| tabs.tabs.iter().map(move |tab| (window.as_str(), tab)))
    }

    /// The window that has tab `id`.
    pub(crate) fn window_of(&self, id: u32) -> Option<String> {
        self.all()
            .find(|(_, tab)| tab.id == id)
            .map(|(window, _)| window.to_string())
    }

    fn labelled(&mut self, label: &str) -> Option<&mut Tab> {
        self.windows
            .values_mut()
            .flat_map(|tabs| tabs.tabs.iter_mut())
            .find(|tab| tab.label == label)
    }
}

#[derive(Default)]
pub(crate) struct Browser {
    pub(crate) tabs: Mutex<Windows>,
    /// The window of the app that had the keyboard last ([`focused`]); empty for the main one.
    last: Mutex<String>,
    /// Held while a chrome is made ([`chrome::ensure`]): two callers would each make it.
    making: Mutex<()>,
    /// The chrome is about to be told ([`chrome::tell_soon`]).
    telling: AtomicBool,
    /// The visits not in their history file yet ([`record`]).
    visits: Mutex<Vec<store::Visit>>,
    /// Held while the history files are written or cleared.
    history: Mutex<()>,
}

/// The webview label of the website tab `id`.
pub(crate) fn label_of(id: u32) -> String {
    format!("web-{id}")
}

/// `window` of the app has the keyboard now.
pub(crate) fn focused(app: &AppHandle, window: &str) {
    *moqui_lib::sync::lock(&browser(app).last) = window.to_string();
}

/// The window of the app that had the keyboard last, for what comes from none of them (a global key, the quick
/// viewer); the main one when that window has gone.
pub(crate) fn last_window(app: &AppHandle) -> String {
    let last = moqui_lib::sync::lock(&browser(app).last).clone();
    if app.get_window(&last).is_some() {
        last
    } else {
        MAIN.to_string()
    }
}

/// Whether tab `id` is the one in front of `window`.
pub(crate) fn is_front(app: &AppHandle, window: &str, id: u32) -> bool {
    moqui_lib::sync::lock(&browser(app).tabs)
        .of(window)
        .is_some_and(|tabs| tabs.front == Some(id) && !tabs.expanded)
}

/// Whether the main window shows Home, under no other tab nor its menu: whole, or as the side panel.
pub(crate) fn home_shows(app: &AppHandle) -> bool {
    moqui_lib::sync::lock(&browser(app).tabs)
        .of(MAIN)
        .is_none_or(|tabs| !tabs.expanded && (tabs.front.is_none() || tabs.column_told))
}

/// The labels of the tabs that show pages of the app.
pub(crate) fn page_labels(app: &AppHandle) -> Vec<String> {
    moqui_lib::sync::lock(&browser(app).tabs)
        .all()
        .filter(|(_, tab)| tab.kind == Kind::Page)
        .map(|(_, tab)| tab.label.clone())
        .collect()
}

/// The label of the webview of tab `id`.
pub(crate) fn label_of_tab(app: &AppHandle, id: u32) -> Option<String> {
    moqui_lib::sync::lock(&browser(app).tabs)
        .all()
        .find(|(_, tab)| tab.id == id)
        .map(|(_, tab)| tab.label.clone())
}

/// The website in front in `window`; none when that is a page of the app.
pub(crate) fn front_site(app: &AppHandle, window: &str) -> Option<Tab> {
    moqui_lib::sync::lock(&browser(app).tabs)
        .of(window)
        .and_then(Tabs::in_front)
        .filter(|tab| tab.kind == Kind::Web)
        .cloned()
}

pub(crate) fn browser(app: &AppHandle) -> &Browser {
    app.state::<Browser>().inner()
}

/// The address of the website in front in the window used last, as its frame events last told it (never a webview's getter, which waits on
/// the main thread): the quick viewer lists the items for its site first (plans/archive/Autofill-Tools.md §3.7).
pub(crate) fn front_url(app: &AppHandle) -> Option<String> {
    front_site(app, &last_window(app))
        .map(|tab| tab.url)
        .filter(|url| !url.is_empty())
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

/// Whether websites open in tabs in this run: Chromium's sandbox is on, and the user chose it.
pub(crate) fn websites_allowed(app: &AppHandle) -> bool {
    crate::os::sandbox::web_tabs_allowed() && root(app).is_some_and(|root| store::settings(&root).websites)
}

/// The tray's "Websites in tabs…": the menu of the main window's tabs, at its settings for websites.
pub(crate) fn show_menu(app: &AppHandle) {
    crate::show_main(app);
    let app = app.clone();
    tauri::async_runtime::spawn(async move {
        let Some(window) = app.get_window("main") else { return };
        if let Some(client) = app.try_state::<crate::client::Client>() {
            if client.core.current().is_none() {
                crate::backup::notify(&app, "Websites in tabs", Some("Sign in to an account first."));
                return;
            }
        } else if !app
            .get_webview("main")
            .and_then(|view| view.url().ok())
            .is_some_and(|page| crate::node_origin(&app).is_some_and(|node| page.origin() == node.origin()))
        {
            crate::backup::notify(&app, "Websites in tabs", Some("Wait for the node to start."));
            return;
        }
        if let Err(err) = chrome::ensure(&app, &window) {
            tracing::warn!("Could not open the tabs' menu: {err}");
            return;
        }
        set_expanded(&app, MAIN, true);
        if let Some(menu) = app.get_webview(chrome::CHROME) {
            let _ = menu.set_focus();
            let _ = menu.eval("window.browserWebsites && window.browserWebsites()");
        }
    });
}

/// Where a link from one of the app's pages to the web goes: a web tab, or the system browser by the user's setting
/// or where there are no tabs. `mailto:`, `tel:` and `sip:` go to their OS handler as before.
pub(crate) fn open_link(app: &AppHandle, url: &Url) {
    let to_tab = matches!(url.scheme(), "http" | "https")
        && websites_allowed(app)
        && root(app).is_some_and(|root| store::settings(&root).links_in_tabs);
    if !to_tab {
        crate::open_externally(url);
        return;
    }
    // off the main thread: a webview is made there, and the caller (a navigation's answer) may be on it
    let handle = app.clone();
    let url = url.clone();
    tauri::async_runtime::spawn(async move {
        let at = last_window(&handle);
        if at == MAIN {
            crate::show_main(&handle);
        }
        if let Err(err) = open(&handle, &at, &url, false) {
            tracing::warn!("The link did not open in a tab ({err}): the system browser");
            crate::open_externally(&url);
        }
    });
}

/// Open the website `url` in a new tab in front in the window `at`, private (off the record) or in the current profile.
/// Never on the main thread: making the webview waits for it.
pub(crate) fn open(app: &AppHandle, at: &str, url: &Url, private: bool) -> Result<u32, String> {
    if !websites_allowed(app) {
        return Err("Websites do not open in tabs: turn that on in the tabs' menu".to_string());
    }
    if guard::tab_goes(url, &node_ports(app)) != guard::TabGoes::Here {
        return Err(match url.scheme() {
            "http" | "https" => "A web tab does not open the app's own pages".to_string(),
            scheme => format!("A web tab does not open {scheme}: addresses"),
        });
    }
    let window = app.get_window(at).ok_or("The window has closed")?;
    let id = new_id(app)?;
    let profile = profile(app);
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
    opened(
        app,
        at,
        Tab {
            id,
            kind: Kind::Web,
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
        },
    );
    Ok(id)
}

/// The id of a new tab, unless there are too many.
pub(crate) fn new_id(app: &AppHandle) -> Result<u32, String> {
    let mut tabs = moqui_lib::sync::lock(&browser(app).tabs);
    if tabs.all().count() >= TABS_MAX {
        return Err(format!("At most {TABS_MAX} tabs are open at once"));
    }
    Ok(tabs.next_id())
}

/// `tab`, whose webview was just made, is in front in `window`.
pub(crate) fn opened(app: &AppHandle, window: &str, tab: Tab) {
    {
        let mut tabs = moqui_lib::sync::lock(&browser(app).tabs);
        let tabs = tabs.of_mut(window);
        tabs.front = Some(tab.id);
        tabs.expanded = false;
        tabs.tabs.push(tab);
    }
    relayout(app, window);
    focus_front(app, window);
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
            let Some(tab) = tab_of(&handle, &tab_label) else {
                return NewWindowResponse::Deny;
            };
            tauri::async_runtime::spawn(async move {
                let at = window_of(&handle, tab.id);
                if let Err(err) = open(&handle, &at, &url, tab.private) {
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
        .all()
        .find(|(_, tab)| tab.label == label)
        .map(|(_, tab)| tab.clone())
}

/// The window that has tab `id`; the main one when the tab has gone.
pub(crate) fn window_of(app: &AppHandle, id: u32) -> String {
    moqui_lib::sync::lock(&browser(app).tabs)
        .window_of(id)
        .unwrap_or_else(|| MAIN.to_string())
}

/// Change the tab of `label`, then tell the chrome in a moment.
pub(crate) fn changed(app: &AppHandle, label: &str, change: impl FnOnce(&mut Tab)) {
    {
        let mut tabs = moqui_lib::sync::lock(&browser(app).tabs);
        let Some(tab) = tabs.labelled(label) else {
            return;
        };
        change(tab);
    }
    chrome::tell_soon(app);
}

/// The webview of the website tab `id`.
pub(crate) fn webview_of(app: &AppHandle, id: u32) -> Option<Webview> {
    app.get_webview(&label_of(id))
}

/// Close tab `id`: a website at once; a page of the app is asked first ([`crate::pages::ask_close`]).
pub(crate) fn close(app: &AppHandle, id: u32) {
    let kind = moqui_lib::sync::lock(&browser(app).tabs)
        .all()
        .find(|(_, tab)| tab.id == id)
        .map(|(_, tab)| tab.kind);
    match kind {
        Some(Kind::Web) => close_site(app, id),
        Some(Kind::Page) => crate::pages::ask_close(app, id),
        None => {}
    }
}

fn close_site(app: &AppHandle, id: u32) {
    // what waited for the tab goes, and a grant given once is taken back while its webview is still there
    site::tab_moved(app, &label_of(id), None);
    passkey::tab_closed(app, id);
    if let Some(webview) = webview_of(app, id) {
        let _ = webview.close();
    }
    gone(app, id);
}

/// Tab `id` has closed: the tab before it comes in front, or Home when it was the last; a window other than the main one
/// closes with its last tab.
pub(crate) fn gone(app: &AppHandle, id: u32) {
    let at = window_of(app, id);
    let empty = {
        let mut tabs = moqui_lib::sync::lock(&browser(app).tabs);
        let tabs = tabs.of_mut(&at);
        tabs.remove(id);
        tabs.tabs.is_empty()
    };
    if empty && at != MAIN {
        if let Some(window) = app.get_window(&at) {
            let _ = window.destroy();
        }
        return;
    }
    relayout(app, &at);
    focus_front(app, &at);
}

/// Tab `id` was put in the window `to` ([`crate::pages::move_to_window`]): it is that window's now, in front.
pub(crate) fn moved(app: &AppHandle, id: u32, to: &str) {
    let from = window_of(app, id);
    if !moqui_lib::sync::lock(&browser(app).tabs).transfer(id, to) {
        return;
    }
    relayout(app, &from);
    relayout(app, to);
    focus_front(app, to);
}

/// Whether `window` has tabs still, which close before it does ([`close_window`]).
pub(crate) fn has_tabs(app: &AppHandle, window: &str) -> bool {
    moqui_lib::sync::lock(&browser(app).tabs)
        .of(window)
        .is_some_and(|tabs| !tabs.tabs.is_empty())
}

/// The person closes a window other than the main one: each of its pages is asked, and it goes with its last tab
/// ([`gone`]). A page with unsaved work that the person stays on keeps the window.
pub(crate) fn close_window(app: &AppHandle, window: &str) {
    let ids: Vec<(u32, Kind)> = moqui_lib::sync::lock(&browser(app).tabs)
        .of(window)
        .map(|tabs| tabs.tabs.iter().map(|tab| (tab.id, tab.kind)).collect())
        .unwrap_or_default();
    let app = app.clone();
    tauri::async_runtime::spawn(async move {
        for (id, kind) in ids {
            match kind {
                Kind::Web => close_site(&app, id),
                Kind::Page => crate::pages::try_close(&app, id),
            }
        }
    });
}

/// `window` has gone, with the tabs it still had.
pub(crate) fn window_gone(app: &AppHandle, window: &str) {
    let left = moqui_lib::sync::lock(&browser(app).tabs).windows.remove(window);
    for tab in left.into_iter().flat_map(|tabs| tabs.tabs) {
        match tab.kind {
            Kind::Web => passkey::tab_closed(app, tab.id),
            Kind::Page => crate::bridge::page_left(app, &tab.label),
        }
    }
}

/// Give `window` the title of its tab in front, and the app's name.
pub(crate) fn title(app: &AppHandle, window: &str) {
    let title = {
        let mut tabs = moqui_lib::sync::lock(&browser(app).tabs);
        let tabs = tabs.of_mut(window);
        let title = tabs
            .in_front()
            .map(|tab| tab.title.trim())
            .filter(|title| !title.is_empty() && *title != "MR Moqui")
            .map_or_else(|| "MR Moqui".to_string(), |title| format!("{title} — MR Moqui"));
        if title == tabs.titled {
            return;
        }
        tabs.titled.clone_from(&title);
        title
    };
    if let Some(window) = app.get_window(window) {
        let _ = window.set_title(&title);
    }
}

/// Close the web tabs of `profile` (an account signed out or switched away from), or of every account (`None`); the
/// node's stay. Off the caller's thread: a close lays the window out again, which asks the window.
pub(crate) fn close_profile_tabs(app: &AppHandle, profile: Option<&str>) {
    let (ids, menus) = {
        let tabs = moqui_lib::sync::lock(&browser(app).tabs);
        let ids: Vec<u32> = tabs
            .all()
            .filter(|(_, tab)| tab.kind == Kind::Web)
            .filter(|(_, tab)| match profile {
                Some(profile) => tab.profile == profile,
                None => tab.profile != "node",
            })
            .map(|(_, tab)| tab.id)
            .collect();
        // The menu can be open on this account's bookmarks and history even before its first tab.
        let menus: Vec<String> = tabs
            .windows
            .iter()
            .filter(|(_, tabs)| tabs.expanded)
            .map(|(window, _)| window.clone())
            .collect();
        (ids, menus)
    };
    if ids.is_empty() && menus.is_empty() {
        return;
    }
    let handle = app.clone();
    tauri::async_runtime::spawn(async move {
        for window in menus {
            set_expanded(&handle, &window, false);
        }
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
        tauri::async_runtime::spawn(async move { select(&app, MAIN, None) });
    }
}

/// Bring Home in front, in the main window: what a tab of any window hands the app (a share, a call, a link).
pub(crate) fn show_home(app: &AppHandle) {
    if last_window(app) != MAIN {
        crate::show_main(app);
    }
    select(app, MAIN, None);
}

/// Bring tab `id` of `window` in front, or Home with none, which only the main window has; it takes the keyboard.
pub(crate) fn select(app: &AppHandle, window: &str, id: Option<u32>) {
    {
        let mut tabs = moqui_lib::sync::lock(&browser(app).tabs);
        let tabs = tabs.of_mut(window);
        if id.map_or(window != MAIN, |id| !tabs.tabs.iter().any(|tab| tab.id == id)) {
            return;
        }
        tabs.front = id;
        tabs.expanded = false;
    }
    relayout(app, window);
    focus_front(app, window);
}

/// Put tab `id` of `window` before the one at `to`, in front.
pub(crate) fn place(app: &AppHandle, window: &str, id: u32, to: usize) {
    moqui_lib::sync::lock(&browser(app).tabs).of_mut(window).place(id, to);
    select(app, window, Some(id));
}

/// Give the keyboard to the tab in front of `window`, within that window only (the runtime's `set_focus`).
fn focus_front(app: &AppHandle, window: &str) {
    let front = moqui_lib::sync::lock(&browser(app).tabs)
        .of(window)
        .and_then(Tabs::in_front)
        .map(|tab| tab.label.clone());
    let label = front.unwrap_or_else(|| MAIN.to_string());
    if let Some(webview) = app
        .get_webview(&label)
        .filter(|webview| webview.window().label() == window)
    {
        let _ = webview.set_focus();
    }
}

/// Open the chrome over `window` (its menu), or put it back.
pub(crate) fn set_expanded(app: &AppHandle, window: &str, on: bool) {
    moqui_lib::sync::lock(&browser(app).tabs).of_mut(window).expanded = on;
    relayout(app, window);
}

/// Ask for the side panel beside a website of the main window, or not. Answers whether the app is laid out as that column now: a window
/// without room for it ([`PAGE_MIN_WIDTH`]) shows the page alone.
pub(crate) fn set_panel(app: &AppHandle, on: bool) -> bool {
    moqui_lib::sync::lock(&browser(app).tabs).of_mut(MAIN).panel = on;
    relayout(app, MAIN);
    moqui_lib::sync::lock(&browser(app).tabs).of_mut(MAIN).column_told
}

fn rect(area: Area) -> Rect {
    Rect {
        position: LogicalPosition::new(area.x, area.y).into(),
        size: LogicalSize::new(area.width.max(1.0), area.height.max(1.0)).into(),
    }
}

/// Put each webview of `window` where the layout says, show the tab in front and hide the others, and tell the app's
/// page and the chrome. Not on the main thread: it asks the window its size.
pub(crate) fn relayout(app: &AppHandle, window: &str) {
    let Some(at) = app.get_window(window) else {
        return;
    };
    let scale = at.scale_factor().unwrap_or(1.0);
    let Ok(size) = at.inner_size().map(|size| size.to_logical::<f64>(scale)) else {
        return;
    };
    let Some(chrome) = app.get_webview(&chrome::label_in(window)) else {
        return;
    };
    let (labels, front, panel, expanded, told) = {
        let mut tabs = moqui_lib::sync::lock(&browser(app).tabs);
        let tabs = tabs.of_mut(window);
        (
            tabs.tabs
                .iter()
                .map(|tab| (tab.label.clone(), Some(tab.id) == tabs.front))
                .collect::<Vec<_>>(),
            tabs.in_front().map(|tab| tab.kind),
            tabs.panel,
            tabs.expanded,
            tabs.column_told,
        )
    };
    let placed = layout(size.width, size.height, front, panel && window == MAIN, expanded);
    if window == MAIN {
        if let Some(home) = app.get_webview(MAIN) {
            // the runtime sizes a window's own webview with it until it is told not to
            let _ = home.set_auto_resize(false);
            let _ = home.set_bounds(rect(placed.app));
        }
    }
    let _ = chrome.set_bounds(rect(placed.chrome));
    for (label, in_front) in labels {
        let Some(webview) = app.get_webview(&label) else {
            continue;
        };
        match placed.page.filter(|_| in_front) {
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
        moqui_lib::sync::lock(&browser(app).tabs).of_mut(window).column_told = placed.column;
        tell_column(app, placed.column);
    }
    if window == MAIN {
        crate::bridge::tell_focus(app, at.is_focused().unwrap_or(false));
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

/// The state of `window`'s tabs for its chrome.
pub(crate) fn state(app: &AppHandle, window: &str) -> Value {
    let (tabs, front, panel, expanded) = {
        let mut tabs = moqui_lib::sync::lock(&browser(app).tabs);
        let tabs = tabs.of_mut(window);
        (
            tabs.tabs.iter().map(Tab::to_json).collect::<Vec<_>>(),
            tabs.front,
            tabs.panel,
            tabs.expanded,
        )
    };
    let settings = root(app).map(|root| store::settings(&root)).unwrap_or_default();
    // what the website in front asks of the user: a permission, a sign-in (§3.1)
    let site = front_site(app, window);
    let mut asks = site.as_ref().map_or_else(
        || json!({ "permissions": [], "auths": [] }),
        |tab| site::state_of(app, &tab.label),
    );
    asks["passkeys"] = json!(site.map(|tab| passkey::state_of(app, tab.id)).unwrap_or_default());
    json!({ "home": window == MAIN, "tabs": tabs, "front": front, "panel": panel, "expanded": expanded,
            "ready": crate::pages::ready(app),
            "settings": settings.to_json(), "chromium": tauri_runtime_cef::chromium_version(), "asks": asks,
            "sandboxed": crate::os::sandbox::web_tabs_allowed() })
}

#[cfg(test)]
mod tests;
