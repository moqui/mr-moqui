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

//! Pages of the app in tabs (docs/ui/Desktop-Client.md "Windows and tabs"). Beside Home, the main window's own webview, a
//! page of the node opens in a child webview of a window, `page-<n>`: with the same profile as Home, so the same
//! sign-in, storage and chat crypto device, which its pages share as a browser's tabs do. A page of a client's server is a
//! tab as well, `remote-<n>`, in its account's profile and with commands of its own (`client::windows::open_remote`).
//!
//! Home owns what there is one of: the calls, the notifications, the tray's counts and presence. A page in a tab has no
//! command for them ([`capability`]); a call it starts or answers opens in Home (`open_in_shell`, [`open_in_home`]).
//!
//! A tab closes as a browser's does: its page is asked, and one with unsaved work may have the person stay. Tauri forgets
//! a webview at `close()` whatever its page says, so the runtime asks ([`ask_close`]) and the tab goes when its browser
//! has ([`closed`]).
//!
//! The other windows (`win-<n>`, [`open_window`]) are the main one's equals for tabs, without Home: a window closes with
//! its last tab, and its tabs with it, each page asked.

use tauri::ipc::CapabilityBuilder;
use tauri::webview::{DownloadEvent, NewWindowResponse, PageLoadEvent};
use tauri::window::{Color, WindowBuilder};
use tauri::{AppHandle, LogicalPosition, LogicalSize, Manager, Url, Webview, WebviewBuilder, WebviewUrl};
use tauri_runtime_cef::{FrameEvent, FrameEventKind, WebContentHooks, WebviewBuilderCefExt};

use crate::browser::{self, keys, Kind, Tab};

/// The number of the next window ([`open_window`]).
static NEXT_WINDOW: std::sync::atomic::AtomicU32 = std::sync::atomic::AtomicU32::new(1);

/// What a page of the node in a tab may call: what is its own (its sockets, printing, its window's screen protection, a
/// picture of itself, sharing a screen), and a call's screen shown in Home. Never what there is one of, which is Home's.
pub(crate) const PERMISSIONS: [&str; 11] = [
    "allow-open-external",
    "allow-desktop-print",
    "allow-secure-screen",
    "allow-capture-sources",
    "allow-capture-choose",
    "allow-capture-overlay",
    "allow-capture-ink",
    "allow-capture-overlay-close",
    "allow-capture-page",
    "allow-open-in-shell",
    "notification:allow-is-permission-granted",
];

/// The capability of the node's pages in tabs, for its `origin`: on the `page-*` webviews alone, as the bridge's is on
/// Home's (`bridge::capability`), with the sockets of the node in process.
pub(crate) fn capability(origin: &str) -> CapabilityBuilder {
    let capability = CapabilityBuilder::new("node-pages").webview("page-*");
    let in_process = origin == crate::node::scheme::NODE_ORIGIN;
    let capability = if in_process {
        capability.local(true)
    } else {
        capability.remote(origin.to_string()).local(false)
    };
    let sockets: &[&str] = if in_process {
        &crate::bridge::SOCKET_PERMISSIONS
    } else {
        &[]
    };
    PERMISSIONS
        .iter()
        .chain(sockets)
        .fold(capability, |capability, permission| capability.permission(*permission))
}

/// Whether `label` is a webview the node's pages show in: Home, or a tab.
pub(crate) fn is_node_page(label: &str) -> bool {
    label == browser::MAIN || label.starts_with("page-")
}

/// Whether a page may open now: the node answers, or a client has an account signed in.
pub(crate) fn ready(app: &AppHandle) -> bool {
    match app.try_state::<crate::client::Client>() {
        Some(client) => client.core.current().is_some_and(|(_, key)| key.is_some()),
        None => crate::node_origin(app).is_some(),
    }
}

/// Open the page `url` of the node, or its first page (`/qapps`) with none, in a new tab in front in `window`. Never on
/// the main thread: making the webview waits for it.
pub(crate) fn open(app: &AppHandle, window: &str, url: Option<&Url>) -> Result<(), String> {
    if crate::client::active(app) {
        let path = url.map_or_else(|| "/qapps".to_string(), path_of);
        return crate::client::windows::open_remote(app, window, &path);
    }
    let node = crate::node_origin(app).ok_or("The node is starting")?;
    let url = url.unwrap_or(&node);
    if url.origin() != node.origin() {
        return Err("Not a page of the node".to_string());
    }
    let id = browser::new_id(app)?;
    let label = format!("page-{id}");
    add(app, window, id, "node", node_page(app, &label, url))
}

/// The path of `url`, with its query.
pub(crate) fn path_of(url: &Url) -> String {
    match url.query() {
        Some(query) => format!("{}?{query}", url.path()),
        None => url.path().to_string(),
    }
}

/// Put the webview of `builder` in front in `window` as the tab `id`, a page of `profile` (the node, or a client's
/// account).
pub(crate) fn add(
    app: &AppHandle,
    window: &str,
    id: u32,
    profile: &str,
    builder: WebviewBuilder<tauri::DynRuntime>,
) -> Result<(), String> {
    let at = app.get_window(window).ok_or("The window has closed")?;
    browser::chrome::ensure(app, &at)?;
    let size = at
        .inner_size()
        .map_err(|err| err.to_string())?
        .to_logical::<f64>(at.scale_factor().unwrap_or(1.0));
    let builder = builder
        .position(LogicalPosition::new(0.0, browser::STRIP_HEIGHT))
        .size(LogicalSize::new(
            size.width,
            (size.height - browser::STRIP_HEIGHT).max(1.0),
        ));
    let webview = at.add_child(builder).map_err(|err| err.to_string())?;
    let _ = webview.set_auto_resize(false);
    let tab = Tab {
        id,
        kind: Kind::Page,
        label: webview.label().to_string(),
        url: String::new(),
        title: "MR Moqui".to_string(),
        private: false,
        profile: profile.to_string(),
        loading: true,
        failed: None,
        zoom: 1.0,
        refused: Vec::new(),
        find: None,
    };
    browser::opened(app, window, tab);
    Ok(())
}

/// Whether `label` is a window other than the main one.
pub(crate) fn is_other_window(label: &str) -> bool {
    label.starts_with("win-")
}

/// Open a new window on the page `url`, or the app's first page, at the `size` a page asked for or the main window's
/// first one. Never on the main thread.
pub(crate) fn open_window(app: &AppHandle, url: Option<&Url>, size: Option<LogicalSize<f64>>) -> Result<(), String> {
    if !ready(app) {
        // the node starts, or a client's sign-in is there
        crate::show_main(app);
        return Err("No page to open yet".to_string());
    }
    // the strip is over the page, which gets the size it asked for
    let (width, height) = size.map_or((1280.0, 860.0), |size| {
        (size.width.max(400.0), size.height.max(300.0) + browser::STRIP_HEIGHT)
    });
    let window = make_window(app, width, height)?;
    if let Err(err) = open(app, window.label(), url) {
        let _ = window.destroy();
        return Err(err);
    }
    Ok(())
}

/// A new window of the app, with nothing in it yet.
fn make_window(app: &AppHandle, width: f64, height: f64) -> Result<tauri::Window, String> {
    let number = NEXT_WINDOW.fetch_add(1, std::sync::atomic::Ordering::Relaxed);
    WindowBuilder::new(app, format!("win-{number}"))
        .title("MR Moqui")
        .inner_size(width, height)
        .min_inner_size(400.0, 300.0)
        .build()
        .map_err(|err| err.to_string())
}

/// Move the tab `id` to a new window of its window's size, the page as it is: nothing loads again. Never on the main
/// thread.
pub(crate) fn move_to_window(app: &AppHandle, id: u32) -> Result<(), String> {
    let page = browser::label_of_tab(app, id)
        .and_then(|label| app.get_webview(&label))
        .ok_or("The tab has closed")?;
    let from = page.window();
    if !moqui_lib::sync::lock(&browser::browser(app).tabs).movable(from.label()) {
        return Ok(());
    }
    let size = from
        .inner_size()
        .map_err(|err| err.to_string())?
        .to_logical::<f64>(from.scale_factor().unwrap_or(1.0));
    let window = make_window(app, size.width.max(400.0), size.height.max(300.0))?;
    let moved = browser::chrome::ensure(app, &window)
        .and_then(|()| crate::bridge::protect_for(app, page.label(), &window))
        .and_then(|()| page.reparent(&window).map_err(|err| err.to_string()));
    if let Err(err) = moved {
        let _ = window.destroy();
        return Err(format!("The tab did not move: {err}"));
    }
    browser::moved(app, id, window.label());
    crate::bridge::protect(&from);
    Ok(())
}

/// The tray's and the menu's New tab: in the window used last, brought in front; the sign-in or the splash page while
/// there is no page to open.
pub(crate) fn new_tab(app: &AppHandle) {
    let app = app.clone();
    tauri::async_runtime::spawn(async move {
        let at = browser::last_window(&app);
        match app.get_window(&at) {
            Some(window) if at != browser::MAIN => {
                let _ = window.unminimize();
                let _ = window.set_focus();
            }
            _ => crate::show_main(&app),
        }
        if ready(&app) {
            keys::run(&app, &at, keys::Action::NewTab);
        }
    });
}

/// The builder of a node page's webview: Home's bridge, told that it is a tab (`bridge.js`).
fn node_page(app: &AppHandle, label: &str, url: &Url) -> WebviewBuilder<tauri::DynRuntime> {
    let (navigating, opening, opening_label) = (app.clone(), app.clone(), label.to_string());
    page(app, label, url)
        .initialization_script(format!("window.__moquiPageTab = true;\n{}", crate::bridge::SCRIPT))
        .on_navigation(move |url| crate::stays_in_app(&navigating, url, crate::node_origin(&navigating).as_ref()))
        .on_new_window(move |url, features| new_window(&opening, &opening_label, &url, features.size()))
}

/// What a tab shows until its page draws: a grey halfway between the page's dark and its light, as which of them the user has is
/// known only to the page. White would flash in dark mode.
const STARTING: Color = Color(0x77, 0x77, 0x77, 0xff);

/// A document that sets no background (a print page, a text file) would keep [`STARTING`]: it gets the one a browser gives it.
const BACKGROUND: &str = r#"document.addEventListener("DOMContentLoaded", () => {
    const clear = (el) => { const s = getComputedStyle(el); return s.backgroundImage === "none" && /^(transparent|rgba\(.*, 0\))$/.test(s.backgroundColor); };
    const html = document.documentElement;
    if (clear(html) && (!document.body || clear(document.body))) html.style.backgroundColor = "Canvas";
});"#;

/// What every page of the app in a tab has, a node's or a client's server's: its downloads, its permissions, its keys,
/// its title and state in the strip, and its end.
pub(crate) fn page(app: &AppHandle, label: &str, url: &Url) -> WebviewBuilder<tauri::DynRuntime> {
    let (titles, frames, frame_label) = (app.clone(), app.clone(), label.to_string());
    WebviewBuilder::new(label, WebviewUrl::External(url.clone()))
        .background_color(STARTING)
        .initialization_script(BACKGROUND)
        .on_download(on_download)
        .on_permission_request(crate::bridge::on_permission)
        .on_page_load(|webview, payload| {
            if payload.event() == PageLoadEvent::Started {
                crate::bridge::page_left(webview.app_handle(), webview.label());
            }
        })
        .web_hooks(hooks(app, label))
        .on_document_title_changed(move |webview, title| {
            browser::changed(&titles, webview.label(), |tab| {
                tab.title = crate::bridge::clip(&title, 300);
            });
        })
        .on_frame_event(move |event| on_frame(&frames, &frame_label, event))
}

/// The runtime's hooks of a page of the app: the keys it leaves alone, and its end.
pub(crate) fn hooks(app: &AppHandle, label: &str) -> WebContentHooks {
    let (left, ended) = (app.clone(), app.clone());
    let (left_label, ended_label) = (label.to_string(), label.to_string());
    WebContentHooks {
        key_left: Some(std::sync::Arc::new(move |key| keys::pressed(&left, &left_label, key))),
        closed: Some(std::sync::Arc::new(move || closed(&ended, &ended_label))),
        ..WebContentHooks::default()
    }
}

/// A main-frame event of the page in tab `label`.
fn on_frame(app: &AppHandle, label: &str, event: FrameEvent) {
    if !event.is_main {
        return;
    }
    match event.kind {
        FrameEventKind::AddressChanged { url } => browser::changed(app, label, |tab| tab.url = url.to_string()),
        FrameEventKind::LoadingStateChanged { is_loading } => {
            browser::changed(app, label, |tab| tab.loading = is_loading);
        }
        FrameEventKind::DocumentCommitted { url } => {
            browser::changed(app, label, |tab| {
                tab.url = url.to_string();
                tab.failed = None;
            });
        }
        FrameEventKind::NavigationFailed { .. } => browser::changed(app, label, |tab| {
            tab.failed = Some("The page did not open".to_string());
        }),
        FrameEventKind::RendererTerminated => browser::changed(app, label, |tab| {
            tab.failed = Some("The page stopped working: close the tab and open it again".to_string());
        }),
        _ => {}
    }
}

/// Where a window a page of the node asks for opens (`window.open`, a link with a target, a Ctrl+click).
#[derive(Debug, PartialEq, Eq)]
pub(crate) enum Opens {
    /// A tab of the page's window.
    Tab,
    /// A window of its own: the page gave it a size.
    Window,
    /// A window the page holds and writes to (`about:blank`, a `blob:`): a sign-in elsewhere, a print.
    Popup,
    /// Not here: the web goes where `stays_in_app` sends it, anything else nowhere.
    Elsewhere,
}

pub(crate) fn opens(url: &Url, node: Option<&Url>, sized: bool) -> Opens {
    match url.scheme() {
        "about" | "blob" if crate::node_goes(url, node, &crate::splash::base()) == crate::NodeGoes::Here => {
            Opens::Popup
        }
        "http" | "https" if node.is_some_and(|node| node.origin() == url.origin()) => {
            if sized {
                Opens::Window
            } else {
                Opens::Tab
            }
        }
        _ => Opens::Elsewhere,
    }
}

/// Open `url` in a tab of the window that the page `label` is in, off this thread.
pub(crate) fn open_beside(app: &AppHandle, label: &str, url: &Url) {
    let (app, label, url) = (app.clone(), label.to_string(), url.clone());
    tauri::async_runtime::spawn(async move {
        let window = browser::tab_of(&app, &label)
            .map_or_else(|| browser::MAIN.to_string(), |tab| browser::window_of(&app, tab.id));
        if let Err(err) = open(&app, &window, Some(&url)) {
            tracing::warn!("A page's link did not open in a tab: {err}");
        }
    });
}

/// Open `url` in a window of its own, of the `size` its page asked for, off this thread.
pub(crate) fn open_sized(app: &AppHandle, url: &Url, size: Option<LogicalSize<f64>>) {
    let (app, url) = (app.clone(), url.clone());
    tauri::async_runtime::spawn(async move {
        if let Err(err) = open_window(&app, Some(&url), size) {
            tracing::warn!("A page's window did not open: {err}");
        }
    });
}

/// The answer to a new window that the node's page in `label` asks for.
pub(crate) fn new_window(
    app: &AppHandle,
    label: &str,
    url: &Url,
    size: Option<LogicalSize<f64>>,
) -> NewWindowResponse<tauri::DynRuntime> {
    let node = crate::node_origin(app);
    match opens(url, node.as_ref(), size.is_some()) {
        Opens::Popup => return NewWindowResponse::Allow,
        Opens::Window => open_sized(app, url, size),
        Opens::Tab => open_beside(app, label, url),
        // the web opens in the system browser or a web tab; the app's own bundled pages in none
        Opens::Elsewhere => {
            let _ = crate::stays_in_app(app, url, node.as_ref());
        }
    }
    NewWindowResponse::Deny
}

/// A download of a page in a tab. A tab opened on a file never shows a page: it closes once the file is saved, or the
/// person saves it nowhere.
fn on_download(webview: Webview, event: DownloadEvent<'_>) -> bool {
    let finished = matches!(event, DownloadEvent::Finished { .. });
    let (app, label) = (webview.app_handle().clone(), webview.label().to_string());
    let allowed = crate::bridge::on_download(webview, event);
    if finished {
        if let Some(tab) = browser::tab_of(&app, &label).filter(|tab| tab.url.is_empty()) {
            tauri::async_runtime::spawn(async move { ask_close(&app, tab.id) });
        }
    }
    allowed
}

/// Ask the page in tab `id` to close; it comes in front first, where it can ask the person about unsaved work.
pub(crate) fn ask_close(app: &AppHandle, id: u32) {
    let window = browser::window_of(app, id);
    if !browser::is_front(app, &window, id) {
        browser::select(app, &window, Some(id));
    }
    try_close(app, id);
}

/// [`ask_close`] where the tab is.
pub(crate) fn try_close(app: &AppHandle, id: u32) {
    let Some(webview) = browser::label_of_tab(app, id).and_then(|label| app.get_webview(&label)) else {
        return;
    };
    let asked = webview.with_webview(|platform| {
        if let Some(cef) = platform.downcast_ref::<tauri_runtime_cef::Webview>() {
            cef.try_close();
        }
    });
    if let Err(err) = asked {
        tracing::warn!("The tab {} was not asked to close: {err}", webview.label());
    }
}

/// The page in `label` has closed: its tab goes, with what the host held for it. On CEF's UI thread, so off it.
fn closed(app: &AppHandle, label: &str) {
    let (app, label) = (app.clone(), label.to_string());
    tauri::async_runtime::spawn(async move {
        crate::bridge::page_left(&app, &label);
        crate::client::window_closed(&app, &label);
        let Some(tab) = browser::tab_of(&app, &label) else {
            return;
        };
        // Tauri still knows the webview, whose browser has gone: it forgets it
        if let Some(webview) = app.get_webview(&label) {
            let _ = webview.close();
        }
        browser::gone(&app, tab.id);
    });
}

/// The node answers again after a restart: the pages in tabs load again, as Home does.
pub(crate) fn reload(app: &AppHandle) {
    for label in browser::page_labels(app) {
        if let Some(webview) = app.get_webview(&label) {
            let _ = webview.reload();
        }
    }
}

/// `path`, a page of the node that a page in a tab asks Home to show (a call's screen, a chat room): the URL to follow,
/// for a path under the apps alone.
pub(crate) fn home_link(path: &str, node: &Url) -> Result<Url, String> {
    let refused = || format!("Home does not show {}", crate::bridge::clip(path, 200));
    let plain = ["/qapps/", "/apps/"].iter().any(|apps| path.starts_with(apps))
        && !path.chars().any(|c| c.is_control() || c == '\\');
    let url = crate::bridge::node_link(path, Some(node))
        .filter(|_| plain)
        .ok_or_else(refused)?;
    // a path that leaves the apps (`/qapps/../`) is another place than it says
    if url.path().starts_with("/qapps/") || url.path().starts_with("/apps/") {
        Ok(url)
    } else {
        Err(refused())
    }
}

/// `open_in_shell` of a page of the node in a tab: Home comes in front and follows `path`, staying loaded.
pub(crate) fn open_in_home(app: &AppHandle, webview: &Webview, path: &str) -> Result<(), String> {
    let node = crate::node_origin(app).ok_or("The node is starting")?;
    let here = webview.url().is_ok_and(|url| url.origin() == node.origin());
    if !webview.label().starts_with("page-") || !here {
        return Err("Only a page in a tab shows a screen in Home".to_string());
    }
    let link = home_link(path, &node)?;
    crate::show_main(app);
    browser::select(app, browser::MAIN, None);
    crate::bridge::open_in_page(app, link.as_str());
    Ok(())
}

#[cfg(test)]
#[path = "pages_tests.rs"]
mod tests;
