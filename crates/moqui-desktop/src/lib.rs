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

//! The desktop app: an MR Moqui node in the app's own process, shown in a Tauri window on Chromium (CEF)
//! (plans/archive/Mobile-Desktop.md, configuration 2, first stage). The window opens on a splash page, then goes to the node's
//! `/qapps` on its loopback port, a browser session on the node's own origin as on the web. Closing the window hides it
//! to the tray; quitting stops the node and its Postgres before the process ends.
//!
//! In the `client` mode (configuration 3, [`client`]) there is no node here: the window is the bundled shell of a
//! client of a remote server.

mod backup;
mod backup_key;
mod bridge;
mod browser;
mod capture;
mod client;
mod download;
mod node;
mod os;
mod pages;
mod pdf;
mod printing;
mod runtime_dir;
mod scheme;
mod splash;
mod tools;
mod updates;
mod wake;

use std::path::PathBuf;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex, OnceLock};

use node::{Event, Node};
use tauri::menu::{Menu, MenuItem};
use tauri::tray::{MouseButton, MouseButtonState, TrayIconBuilder, TrayIconEvent};
use tauri::{AppHandle, Manager, RunEvent, Url, WebviewUrl, WebviewWindow, WebviewWindowBuilder, WindowEvent};
use tauri_runtime_cef::WebviewWindowBuilderCefExt;

/// The node of this app, until it quits, and what it was started with, for a restart.
#[derive(Default)]
struct NodeState {
    node: Mutex<Option<Node>>,
    started_with: Mutex<Option<NodeStart>>,
    /// The node's `/qapps` once it listens: the window may go to its origin.
    origin: Arc<OnceLock<Url>>,
    /// A restart is under way; another one waits for it to end.
    restarting: AtomicBool,
}

/// The mode of the node this run started, once it has.
pub(crate) fn node_mode(app: &AppHandle) -> Option<node::Mode> {
    let state = app.try_state::<NodeState>()?;
    let started = moqui_lib::sync::lock(&state.started_with);
    started.as_ref().map(|start| start.mode)
}

/// The node's origin once it listens (the sidecar's loopback port, or the scheme of the node in process).
pub(crate) fn node_origin(app: &AppHandle) -> Option<Url> {
    app.try_state::<NodeState>()?.origin.get().cloned()
}

/// How the node was started: a restart starts it again the same way, on the same port.
#[derive(Clone)]
struct NodeStart {
    mode: node::Mode,
    runtime: PathBuf,
    port: u16,
    /// Beside the listen properties: the backup's (`backup::node_properties`).
    properties: Vec<(&'static str, String)>,
}

/// Run the app. Returns when it quits.
pub fn run() {
    if os::starts_again_with_less() || !os::single_instance() {
        return;
    }
    let context = tauri::generate_context!();
    let builder = updates::setup(
        client::register(bridge::setup(tauri::Builder::default().runtime(cef())))
            .register_asynchronous_uri_scheme_protocol(node::scheme::NODE_SCHEME, node::scheme::handle),
        context.config(),
    );
    let app = builder.manage(NodeState::default()).setup(|app| {
        let handle = app.handle().clone();
        os::sandbox::warn_once(&handle);
        let mode = node::mode_of_run(&handle.path().app_config_dir()?);
        if mode == node::Mode::Client {
            install_logging();
            client::start(&handle)?;
            tools::setup(&handle, false);
            bridge::client_started(&handle);
            tray(&handle, mode)?;
            os::setup(&handle);
            os::client_started();
            return Ok(());
        }
        if mode == node::Mode::InProcess {
            // the window's cookies of the node, which the host keeps, and its pages' sockets
            let jar = node::Jar::open(handle.path().app_config_dir()?.join("node-cookies"));
            handle.manage(node::scheme::Local::new(jar));
            handle.manage(moqui_client::bridge::Sockets::default());
        }
        let origin = Arc::clone(&handle.state::<NodeState>().origin);
        splash::set_first_start(splash::first_start_of(runtime_location(&handle)?.writable()));
        main_window(&handle, &origin)?;
        tools::setup(&handle, true);
        tray(&handle, mode)?;
        os::setup(&handle);
        start_node(&handle)?;
        backup::refresh_last(&handle);
        wake::watch(&handle);
        Ok(())
    });
    let app = match app.build(context) {
        Ok(app) => app,
        Err(err) => {
            eprintln!("moqui-desktop: the app did not start: {err}");
            std::process::exit(1);
        }
    };
    app.run(|app, event| match event {
        RunEvent::WindowEvent {
            label,
            event: WindowEvent::CloseRequested { api, .. },
            ..
        } if label == "main" => {
            api.prevent_close();
            if let Some(window) = app.get_window("main") {
                let _ = window.hide();
            }
            os::window_closed(app);
            bridge::tell_focus(app, false);
            tools::call::main_focus(app, false);
        }
        RunEvent::WindowEvent {
            label,
            event: WindowEvent::Destroyed,
            ..
        } if label.starts_with("remote-") => client::window_closed(app, &label),
        // another window of the app: its tabs close first, each page asked, and it goes with the last
        RunEvent::WindowEvent {
            label,
            event: WindowEvent::CloseRequested { api, .. },
            ..
        } if pages::is_other_window(&label) && browser::has_tabs(app, &label) => {
            api.prevent_close();
            browser::close_window(app, &label);
        }
        RunEvent::WindowEvent {
            label,
            event: WindowEvent::Destroyed,
            ..
        } if pages::is_other_window(&label) => browser::window_gone(app, &label),
        RunEvent::WindowEvent {
            label,
            event: WindowEvent::Focused(true),
            ..
        } if pages::is_other_window(&label) => browser::focused(app, &label),
        // the main window's page knows whether the user sees it (a call ringing notifies when not: WebrootCall.js)
        RunEvent::WindowEvent {
            label,
            event: WindowEvent::Focused(focused),
            ..
        } if label == "main" => {
            if focused {
                browser::focused(app, &label);
            }
            bridge::tell_focus(app, focused);
            // the call's mini window while the main window is not in front (plans/archive/Autofill-Tools.md §3.9)
            tools::call::main_focus(app, focused);
        }
        // the tabs, the chrome and the side panel follow the window's size
        RunEvent::WindowEvent {
            label,
            event: WindowEvent::Resized(_),
            ..
        } if label == "main" || pages::is_other_window(&label) => {
            // off the main thread: the window's size is asked of it
            let app = app.clone();
            tauri::async_runtime::spawn(async move { browser::relayout(&app, &label) });
        }
        #[cfg(target_os = "macos")]
        RunEvent::Reopen { .. } => show_main(app),
        RunEvent::Opened { urls } => os::opened(app, urls),
        RunEvent::Exit => {
            // a boot waiting on the person for the node's seal ends
            app.state::<node::unlock::Unlock>().cancel();
            os::exit();
            browser::keep_visits(app);
            client::stop(app);
            let node = moqui_lib::sync::lock(&app.state::<NodeState>().node).take();
            if let Some(node) = node {
                tracing::info!("Quitting: stopping the node");
                node.stop();
            }
            os::flatpak::start_again();
        }
        _ => {}
    });
}

/// The Chromium runtime. A development run with `MOQUI_DESKTOP_DEVTOOLS_PORT` set opens the DevTools protocol on that
/// loopback port, so tools can drive and read the window (the repository's CDP clients, `chrome://inspect`). It is
/// never open otherwise: anything that reaches it can read and change every page.
///
/// Media may play with no gesture (`--autoplay-policy=no-user-gesture-required`): a call's ringtone and the other
/// people's audio start in a window hidden to the tray, or one the user has not clicked since it loaded. The app's
/// windows show only its own pages (the node's, or a client's shell and server pages); the web opens in the system
/// browser.
///
/// On Linux a webview covered by another stays `visible` at full rate (`--disable-backgrounding-occluded-windows`): the
/// app's page under a web tab keeps its call, chat and timers going (plans/archive/Autofill-Tools.md D3). Chromium there takes
/// an X11 child window that another covers as occluded and hides its page (timers once a second). macOS kept a covered
/// child webview visible without it (Autofill-Tools §9 item 6), so elsewhere the switch stays off and a window another
/// application covers still rests its pages; Windows is a check of Testing-Needed. A webview the app hides (`hide()`, a
/// web tab not in front) is hidden everywhere.
///
/// Chromium's own requests to Google (plans/archive/Security-Review.md SEC-CLI-123): Safe Browsing is off, as its list updates
/// are a standing request for the app's own windows, which show its servers' pages and send other links to the system
/// browser. The web tabs and their downloads are so not checked against it, which the guide says (docs/ui/Desktop-Client.md
/// "Web tabs"), and links open in the system browser unless the user chooses otherwise. The component updater stays on:
/// it keeps the certificate revocation set and the Certificate Transparency log list current. Spell checking stays on,
/// which fetches a language's dictionary the first time.
fn cef() -> tauri_runtime_cef::Cef {
    let cef = tauri_runtime_cef::Cef::default()
        .autoplay(tauri_runtime_cef::AutoplayPolicy::NoUserGestureRequired)
        .safe_browsing(false);
    #[cfg(target_os = "linux")]
    let cef = cef.command_line_arg("--disable-backgrounding-occluded-windows", None::<String>);
    let port: Option<u16> = std::env::var("MOQUI_DESKTOP_DEVTOOLS_PORT")
        .ok()
        .and_then(|port| port.trim().parse().ok());
    match port {
        Some(port) if tauri::is_dev() => {
            tracing::warn!("DevTools protocol open on 127.0.0.1:{port} (MOQUI_DESKTOP_DEVTOOLS_PORT)");
            // A run without the port pins this local-state preference off, and Chromium keeps it in the profile; the
            // runtime does not turn it back on by itself.
            cef.remote_debugging(tauri_runtime_cef::RemoteDebugging::Port {
                port,
                allowed_origins: Vec::new(),
            })
            .global_preference("devtools.remote_debugging.allowed", true)
        }
        _ => cef,
    }
}

/// The window, on the splash page until the node answers. Links off the node go to the system browser.
fn main_window(app: &AppHandle, origin: &Arc<OnceLock<Url>>) -> tauri::Result<WebviewWindow> {
    let navigation = Arc::clone(origin);
    let linking = app.clone();
    let popping = app.clone();
    // Where the window opens, known before it does: its first navigation is checked against it.
    splash::init(app.config().build.dev_url.as_ref().filter(|_| tauri::is_dev()));
    let window = WebviewWindowBuilder::new(app, "main", WebviewUrl::App(splash::page().into()))
        .title("MR Moqui")
        .inner_size(1280.0, 860.0)
        .min_inner_size(400.0, 300.0)
        .initialization_script(bridge::SCRIPT)
        .on_download(bridge::on_download)
        .on_permission_request(bridge::on_permission)
        .on_page_load(|window, payload| {
            if payload.event() == tauri::webview::PageLoadEvent::Started {
                bridge::page_left(window.app_handle(), window.label());
            }
        })
        .on_navigation(move |url| stays_in_app(&linking, url, navigation.get()))
        .on_new_window(move |url, features| {
            pages::new_window(&popping, browser::MAIN, &url, features.size())
        })
        .web_hooks(pages::hooks(app, browser::MAIN))
        .build()?;
    if let Ok(opened) = window.url() {
        if matches!(opened.scheme(), "http" | "https") && opened.origin() != splash::base().origin() {
            tracing::warn!(
                "The window opened on {opened}, not on {}; the splash page may not load",
                splash::base()
            );
        }
    }
    browser::chrome::begin(app, browser::MAIN);
    Ok(window)
}

/// Whether the window may go to `url`: the app's own pages and the node's origin. Anything else on the web opens in a
/// web tab or the system browser (`browser::open_link`), `mailto:` and `tel:` links in the handler the OS has for
/// them, and the window stays; any other scheme goes nowhere.
fn stays_in_app(app: &AppHandle, url: &Url, node: Option<&Url>) -> bool {
    match node_goes(url, node, &splash::base()) {
        NodeGoes::Here => true,
        NodeGoes::Outside => {
            browser::open_link(app, url);
            false
        }
        NodeGoes::Nowhere => {
            tracing::warn!("The window does not go to a {}: URL", url.scheme());
            false
        }
    }
}

/// Where a navigation of the node's window goes (plans/archive/Security-Review.md SEC-CLI-03).
#[derive(Debug, PartialEq, Eq)]
pub(crate) enum NodeGoes {
    /// The app's own pages (at `app`, a development run's dev server or `tauri.localhost`), the node's origin,
    /// `about:blank`, or a `blob:` of one of them (a page's inline answer with no file name, `WebrootVue.qvt.js`).
    Here,
    /// The web, or a `mailto:`, `tel:` or `sip:` link: the system browser or handler.
    Outside,
    /// Any other scheme (`file:`, `data:`, `chrome:`, a `blob:` of another origin): nowhere.
    Nowhere,
}

pub(crate) fn node_goes(url: &Url, node: Option<&Url>, app: &Url) -> NodeGoes {
    // a blob's origin is the document's that made it
    let own = |at: &Url| {
        let origin = at.origin().ascii_serialization();
        origin == "http://tauri.localhost"
            || origin == app.origin().ascii_serialization()
            || node.is_some_and(|node| origin == node.origin().ascii_serialization())
    };
    match url.scheme() {
        "http" | "https" if own(url) => NodeGoes::Here,
        "http" | "https" | "mailto" | "tel" | "sip" => NodeGoes::Outside,
        "about" if url.as_str() == "about:blank" => NodeGoes::Here,
        "blob" if own(url) => NodeGoes::Here,
        _ => NodeGoes::Nowhere,
    }
}

pub(crate) fn open_externally(url: &Url) {
    #[cfg(target_os = "macos")]
    let opener = "open";
    #[cfg(not(target_os = "macos"))]
    let opener = "xdg-open";
    if let Err(err) = std::process::Command::new(opener).arg(url.as_str()).spawn() {
        tracing::warn!("Could not open {url} with {opener}: {err}");
    }
}

/// The main window can have child webviews even after the last web tab closes. Tauri's
/// `get_webview_window` only finds a window with a single webview.
pub(crate) fn show_main(app: &AppHandle) {
    if let Some(window) = app.get_window("main") {
        let _ = window.show();
        let _ = window.unminimize();
        let _ = window.set_focus();
    }
}

/// The tray's Developer tools, kept to show again what is when the person changes their mind ([`ask_host_access`]).
struct DevToolsItem(tauri::menu::CheckMenuItem<tauri::DynRuntime>);

/// The tray's New window and New tab, off until the node answers.
struct PageItems([MenuItem<tauri::DynRuntime>; 2]);

/// The menu bar on macOS: Tauri's own, with New Window, New Tab and Close Tab in File. Its Close Window items go, whose
/// ⌘W would close a window under its tabs. Elsewhere there is no menu bar, and the pages' keys are the hooks'
/// (`browser::keys`). The items' events come to the tray's handler ([`on_menu`]), which hears every menu's.
fn menu_bar(app: &AppHandle) -> tauri::Result<Menu<tauri::DynRuntime>> {
    use tauri::menu::MenuItemKind;
    let menu = Menu::default(app)?;
    for item in menu.items()? {
        let MenuItemKind::Submenu(submenu) = item else { continue };
        for inner in submenu.items()? {
            if let MenuItemKind::Predefined(close) = &inner {
                if close.text()?.starts_with("Close") {
                    submenu.remove(close)?;
                }
            }
        }
        if submenu.text()? == "File" {
            for (at, (id, text, key)) in [
                ("new-window", "New Window", "CmdOrCtrl+N"),
                ("new-tab", "New Tab", "CmdOrCtrl+T"),
                ("close-tab", "Close Tab", "CmdOrCtrl+W"),
            ]
            .into_iter()
            .enumerate()
            {
                submenu.insert(&MenuItem::with_id(app, id, text, true, Some(key))?, at)?;
            }
        }
    }
    Ok(menu)
}

/// A choice in the tray's menu, or in macOS's menu bar.
fn on_menu(app: &AppHandle, id: &str) {
    let in_last = |action: browser::keys::Action| {
        let app = app.clone();
        tauri::async_runtime::spawn(async move { browser::keys::run(&app, &browser::last_window(&app), action) });
    };
    match id {
        "show" => show_main(app),
        "new-window" => in_last(browser::keys::Action::NewWindow),
        "new-tab" => pages::new_tab(app),
        "close-tab" => in_last(browser::keys::Action::CloseTab),
        "quick-access" => tools::viewer::show(app),
        "web-tabs" => browser::show_menu(app),
        "restart-node" => restart(app),
        "node-mode" => switch_node_mode(app),
        "node-ports" => os::open_node_page(app, "/qapps/system/Conf/ServicesPorts"),
        "node-devtools" => switch_dev_tools(app),
        "client-mode" => switch_client_mode(app),
        "quit" => app.exit(0),
        id => {
            let _ = os::on_menu_event(app, id) || backup::on_menu_event(app, id) || updates::on_menu_event(app, id);
        }
    }
}

/// The tray icon: Show, or a left click on the icon, brings the window back, New window and New tab open a page of the
/// app, Restart node stops and starts the node, the
/// node item switches its mode, Services and ports opens the page that turns the node's listeners on, Developer tools
/// makes the node a dev instance with the Dev AIDE (a build with `devtools`), the client item makes the app a client of a
/// server (or a node again), Quit stops the node and quits. A client has no node items and no backups.
fn tray(app: &AppHandle, mode: node::Mode) -> tauri::Result<()> {
    let show = MenuItem::with_id(app, "show", "Show MR Moqui", true, None::<&str>)?;
    // the quick viewer (plans/archive/Autofill-Tools.md §3.7), also on its global key
    let quick = MenuItem::with_id(
        app,
        "quick-access",
        "Quick access…",
        true,
        Some(tools::keys::QUICK_ACCESS),
    )?;
    let quit = MenuItem::with_id(app, "quit", "Quit", true, None::<&str>)?;
    let client_label = if mode == node::Mode::Client {
        "Use the node on this computer"
    } else {
        "Use as a client of a server"
    };
    let client_mode = MenuItem::with_id(app, "client-mode", client_label, true, None::<&str>)?;
    let menu = if mode == node::Mode::Client {
        Menu::with_items(app, &[&show, &quick, &client_mode, &quit])?
    } else {
        let restart_node = MenuItem::with_id(app, "restart-node", "Restart node", true, None::<&str>)?;
        let node_mode = node_mode_item(app)?;
        let menu = Menu::with_items(app, &[&show, &quick, &restart_node, &node_mode, &client_mode, &quit])?;
        // the node's listeners, each off or on this computer alone until it is changed there (node::listen_defaults)
        let ports = MenuItem::with_id(app, "node-ports", "Services and ports…", true, None::<&str>)?;
        menu.insert(&ports, 4)?;
        // the Dev AIDE and the rest of the dev tools: a build without them has no item
        if cfg!(feature = "devtools") {
            let on = node::dev_tools_on(&app.path().app_config_dir()?);
            let dev_tools = tauri::menu::CheckMenuItem::with_id(
                app,
                "node-devtools",
                "Developer tools (Dev AIDE)",
                true,
                on,
                None::<&str>,
            )?;
            menu.insert(&dev_tools, 4)?;
            app.manage(DevToolsItem(dev_tools));
        }
        menu
    };
    let web_tabs = MenuItem::with_id(app, "web-tabs", "Web tabs…", true, None::<&str>)?;
    menu.insert(&web_tabs, 2)?;
    let page_item = |id: &str, text: &str| MenuItem::with_id(app, id, text, mode == node::Mode::Client, None::<&str>);
    let pages = [page_item("new-window", "New window")?, page_item("new-tab", "New tab")?];
    menu.insert(&pages[0], 1)?;
    menu.insert(&pages[1], 2)?;
    app.manage(PageItems(pages));
    if cfg!(target_os = "macos") {
        app.set_menu(menu_bar(app)?)?;
    }
    os::add_tray_items(app, &menu)?;
    updates::add_tray_item(app, &menu)?;
    if mode != node::Mode::Client {
        backup::add_tray_items(app, &menu)?;
    }
    let mut tray = TrayIconBuilder::with_id("main")
        .tooltip("MR Moqui")
        .menu(&menu)
        .on_menu_event(|app, event| on_menu(app, event.id().as_ref()));
    // a left click shows the window, as the menu's first item does; on macOS it opens the menu, as menu bar icons do
    if cfg!(not(target_os = "macos")) {
        tray = tray.show_menu_on_left_click(false).on_tray_icon_event(|tray, event| {
            if shows_main(&event) {
                show_main(tray.app_handle());
            }
        });
    }
    if let Some(icon) = app.default_window_icon() {
        tray = tray.icon(icon.clone());
    }
    tray.build(app)?;
    Ok(())
}

/// Whether a tray icon's event is the left click that shows the window: once a click, when the button goes up.
fn shows_main(event: &TrayIconEvent) -> bool {
    matches!(
        event,
        TrayIconEvent::Click {
            button: MouseButton::Left,
            button_state: MouseButtonState::Up,
            ..
        }
    )
}

/// The tray item that shows where the node runs, in process or as the `moqui` sidecar; choosing it switches.
fn node_mode_item<R: tauri::Runtime>(app: &AppHandle<R>) -> tauri::Result<MenuItem<R>> {
    let mode = node::mode_of_run(&app.path().app_config_dir()?);
    MenuItem::with_id(app, "node-mode", mode.label(), true, None::<&str>)
}

/// Keep the other node mode for the next start, and restart the app into it; quitting stops this node first.
fn switch_node_mode(app: &AppHandle) {
    let switched = app
        .path()
        .app_config_dir()
        .map_err(|err| err.to_string())
        .and_then(|dir| node::switch_mode(&dir, node::mode_of_run(&dir)).map_err(|err| err.to_string()));
    match switched {
        Ok(mode) => {
            tracing::info!("Restarting with the node {}", mode.as_str());
            os::flatpak::request_restart(app);
        }
        Err(err) => tracing::error!("Could not switch the node mode: {err}"),
    }
}

/// Turn the developer tools (the Dev AIDE and the dev tools) on or off from the next start, and restart into it. In a
/// Flatpak they come with access outside its sandbox, which the person gives first ([`ask_host_access`]) and which is
/// taken back with them.
fn switch_dev_tools(app: &AppHandle) {
    let on = !app.path().app_config_dir().is_ok_and(|dir| node::dev_tools_on(&dir));
    if on && os::flatpak::here() && !moqui_lib::flatpak::host_commands() {
        ask_host_access(app);
        return;
    }
    set_dev_tools(app, on);
}

/// Keep whether the node is a dev instance, and restart into it.
fn set_dev_tools(app: &AppHandle, on: bool) {
    let switched = app
        .path()
        .app_config_dir()
        .map_err(|err| err.to_string())
        .and_then(|dir| node::set_dev_tools(&dir, on).map_err(|err| err.to_string()));
    match switched {
        Ok(()) => {
            if !on {
                os::flatpak::revoke();
            }
            tracing::info!("Restarting with the developer tools {}", if on { "on" } else { "off" });
            os::flatpak::request_restart(app);
        }
        Err(err) => tracing::error!("Could not change the developer tools: {err}"),
    }
}

/// Before the developer tools go on in a Flatpak: say what they need outside its sandbox and give the command that allows
/// it, which only the person can run. They go on without it too, and then work on what is in the sandbox.
fn ask_host_access(app: &AppHandle) {
    let command = os::flatpak::grant_command();
    let description = format!(
        "Developer tools work with the files in your home folder and with programs on this computer, such as git and your \
         shell. MR Moqui runs in a sandbox that has neither, and only you can open it.\n\nRun this once in a terminal, \
         then choose Restart:\n\n{command}\n\nMR Moqui closes the sandbox again when you turn Developer tools off. Without \
         the command they work on the files and programs in the sandbox alone."
    );
    if let Err(err) = tauri_plugin_clipboard_manager::ClipboardExt::clipboard(app).write_text(command) {
        tracing::warn!("The command was not copied: {err}");
    }
    let handle = app.clone();
    backup::pick(
        app,
        move || {
            rfd::AsyncMessageDialog::new()
                .set_level(rfd::MessageLevel::Info)
                .set_title("Developer tools: the command is copied")
                .set_description(description)
                .set_buttons(rfd::MessageButtons::OkCancelCustom(
                    "Restart".to_string(),
                    "Cancel".to_string(),
                ))
                .show()
        },
        move |answer| {
            // Linux answers Ok for the custom button
            if matches!(answer, rfd::MessageDialogResult::Ok)
                || matches!(&answer, rfd::MessageDialogResult::Custom(label) if label == "Restart")
            {
                set_dev_tools(&handle, true);
            } else if let Some(item) = handle.try_state::<DevToolsItem>() {
                // the click checked it
                let _ = item.0.set_checked(false);
            }
        },
    );
}

/// Make the app a client of a server, or from a client a node in process, from the next start; restart into it.
fn switch_client_mode(app: &AppHandle) {
    let switched = app
        .path()
        .app_config_dir()
        .map_err(|err| err.to_string())
        .and_then(|dir| {
            let next = match node::mode_of_run(&dir) {
                node::Mode::Client => node::Mode::InProcess,
                node::Mode::InProcess | node::Mode::Sidecar => node::Mode::Client,
            };
            node::switch_to(&dir, next).map_err(|err| err.to_string())
        });
    match switched {
        Ok(mode) => {
            tracing::info!("Restarting as {}", mode.as_str());
            os::flatpak::request_restart(app);
        }
        Err(err) => tracing::error!("Could not switch to or from the client: {err}"),
    }
}

/// The app's log: to the console too in a development run.
fn install_logging() {
    if tauri::is_dev() {
        moqui_host::logging::install();
    } else {
        moqui_host::logging::install_without_console();
    }
}

/// Where the node's runtime is, in this run.
fn runtime_location(app: &AppHandle) -> tauri::Result<runtime_dir::Location> {
    let paths = app.path();
    Ok(runtime_dir::Location::choose(
        std::env::var_os("MOQUI_RUNTIME").map(Into::into),
        tauri::is_dev(),
        &paths.resource_dir()?,
        &paths.app_data_dir()?,
    ))
}

/// Find the runtime, pick the port and boot the node; the window goes to the node once it listens, or shows why not.
fn start_node(app: &AppHandle) -> Result<(), Box<dyn std::error::Error>> {
    let paths = app.path();
    let location = runtime_location(app)?;
    // a runtime the app does not keep to itself may be a running server's
    let shared = matches!(location, runtime_dir::Location::Existing(_));
    install_logging();
    let runtime = match location.prepare() {
        Ok(runtime) => runtime,
        Err(err) => {
            start_failed(app, &err);
            return Ok(());
        }
    };
    let answering = if shared { node::served_on_runtime_port(&runtime) } else { None };
    if let Some(port) = answering {
        start_failed(
            app,
            &format!(
                "A server already answers on port {port}, likely on this runtime ({}). Stop it first: two nodes would \
                 share its database.",
                runtime.display()
            ),
        );
        return Ok(());
    }
    os::runtime_chosen(&runtime);
    let port_file = paths.app_config_dir()?.join("node-port");
    let port = node::choose_port(node::saved_port(&port_file))?;
    node::save_port(&port_file, port);
    let mode = node::mode_of_run(&paths.app_config_dir()?);
    tracing::info!("Starting the node {} on {}", mode.as_str(), runtime.display());
    let mut properties = backup::node_properties(app);
    let dev_tools = app.path().app_config_dir().is_ok_and(|dir| node::dev_tools_on(&dir));
    if dev_tools {
        tracing::info!("The node is a dev instance: the Dev AIDE and the dev tools (Developer tools in the tray)");
    }
    properties.extend(node::purpose_properties(dev_tools));
    properties.extend(node::setup_properties(mode));
    let start = NodeStart {
        mode,
        runtime,
        port,
        properties,
    };
    *moqui_lib::sync::lock(&app.state::<NodeState>().started_with) = Some(start.clone());
    launch_node(app, start);
    Ok(())
}

/// Start the node as `start` says; the window goes to the node once it listens, or shows why not.
fn launch_node(app: &AppHandle, start: NodeStart) {
    let NodeStart {
        mode,
        runtime,
        port,
        properties,
    } = start;
    let origin = Arc::clone(&app.state::<NodeState>().origin);
    let events_app = app.clone();
    let prompts = app.state::<node::unlock::Unlock>().begin();
    let answers = node::unlock::Answers::new(app, &runtime, Arc::clone(&prompts));
    let node = Node::start(
        mode,
        runtime,
        port,
        properties,
        answers,
        move |event| match event {
            Event::Started(address) => {
                let (app, origin) = (events_app.clone(), Arc::clone(&origin));
                once_saved(&prompts, move || node_listens(&app, &origin, &format!("http://{address}/qapps")));
            }
            Event::StartedInProcess(local) => {
                if let Some(state) = events_app.try_state::<node::scheme::Local>() {
                    state.started(local);
                }
                pdf::install_if_none(&events_app);
                let (app, origin) = (events_app.clone(), Arc::clone(&origin));
                once_saved(&prompts, move || {
                    node_listens(&app, &origin, &format!("{}/qapps", node::scheme::NODE_ORIGIN));
                });
            }
            Event::Failed(err) => {
                let app = events_app.clone();
                once_saved(&prompts, move || start_failed(&app, &err));
            }
            Event::Stopped { restart: true } => os::flatpak::request_restart(&events_app),
            Event::Stopped { restart: false } => events_app.exit(0),
        },
    );
    // A sidecar binary that is not there is said on the splash page, as other start failures are.
    let node = match node {
        Ok(node) => node,
        Err(err) => {
            start_failed(app, &err.to_string());
            return;
        }
    };
    *moqui_lib::sync::lock(&app.state::<NodeState>().node) = Some(node);
}

/// Send the window on with `go`, at once or, while a new seal's recovery shares are on the splash page, once the person
/// has saved them: the node starts behind them, and neither its pages nor its failure may take them away. Never waits
/// on the caller's thread, which is the node's.
fn once_saved(prompts: &Arc<node::unlock::Prompts>, go: impl FnOnce() + Send + 'static) {
    if !prompts.shows_shares() {
        go();
        return;
    }
    let prompts = Arc::clone(prompts);
    let spawned = std::thread::Builder::new()
        .name("moqui-desktop-shares".to_string())
        .spawn(move || {
            if prompts.shares_saved() {
                go();
            } else {
                tracing::warn!("The recovery shares of this node's seal were not saved: the next start shows a new set");
            }
        });
    if let Err(err) = spawned {
        tracing::error!("Could not wait for the recovery shares to be saved: {err}");
    }
}

/// The node answers at `qapps` (its `/qapps`, on its loopback port or the app scheme): its origin may call the bridge's
/// commands, and the window goes there (or to a link opened before it started).
fn node_listens(app: &AppHandle, origin: &OnceLock<Url>, qapps: &str) {
    match Url::parse(qapps) {
        Ok(url) => {
            let _ = origin.set(url.clone());
            splash::set_first_start(false);
            bridge::node_started(app, &url);
            let url = os::node_started(url);
            if let Some(window) = app.get_webview("main") {
                if let Err(err) = window.navigate(url) {
                    start_failed(app, &format!("could not open {qapps}: {err}"));
                }
            }
            pages::reload(app);
            browser::chrome::tell(app);
            if let Some(items) = app.try_state::<PageItems>() {
                for item in &items.0 {
                    let _ = item.set_enabled(true);
                }
            }
        }
        Err(err) => start_failed(app, &format!("{qapps} is not a URL: {err}")),
    }
}

/// Restart the node: the tray's Restart node, and the splash page's Restart button. A sidecar is stopped and started
/// again in the same mode on the same port, on a thread of its own since the stop can take a while. A node in process
/// that booted, or tried to, is restarted with the app: the framework is booted once per process. A node that never
/// got as far as starting (no runtime, a server on its port) is looked for again from the start.
fn restart(app: &AppHandle) {
    // a client of a server has no node (the splash page's command is granted to the main window's local pages)
    if client::active(app) {
        return;
    }
    let state = app.state::<NodeState>();
    if state.restarting.swap(true, Ordering::SeqCst) {
        return;
    }
    let started_with = moqui_lib::sync::lock(&state.started_with).clone();
    if started_with
        .as_ref()
        .is_some_and(|start| start.mode == node::Mode::InProcess)
    {
        tracing::info!("Restarting the app to restart the node in process");
        os::flatpak::request_restart(app);
        return;
    }
    let app = app.clone();
    let spawned = std::thread::Builder::new()
        .name("moqui-desktop-restart".to_string())
        .spawn(move || {
            tracing::info!("Restarting the node");
            if let Some(window) = app.get_webview("main") {
                let _ = window.navigate(splash::url(None));
            }
            let node = moqui_lib::sync::lock(&app.state::<NodeState>().node).take();
            if let Some(node) = node {
                node.stop();
            }
            match started_with {
                Some(start) => launch_node(&app, start),
                None => {
                    if let Err(err) = start_node(&app) {
                        start_failed(&app, &err.to_string());
                    }
                }
            }
            app.state::<NodeState>().restarting.store(false, Ordering::SeqCst);
        });
    if let Err(err) = spawned {
        tracing::error!("Could not restart the node: {err}");
        state.restarting.store(false, Ordering::SeqCst);
    }
}

/// Show `message` on the splash page, going back to it from the node's pages when the node fails after it started.
fn start_failed(app: &AppHandle, message: &str) {
    tracing::error!("The node did not start: {message}");
    if let Some(window) = app.get_webview("main") {
        if let Err(err) = window.navigate(splash::url(Some(message))) {
            tracing::error!("Could not show the error on the splash page: {err}");
        }
    }
}

#[cfg(test)]
#[path = "lib_tests.rs"]
mod tests;
