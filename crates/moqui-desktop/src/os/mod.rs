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

//! The app's OS integration (plans/archive/Mobile-Desktop.md §4 configuration 1, "Desktop features"): one instance per
//! user ([`instance`]), start at login ([`autostart`]), and the `mailto:`, `tel:` and `sip:` handler
//! ([`links`], [`handlers`]). `lib.rs` calls the entry points
//! here from the app's events; the state they share is in this module, since a later launch can arrive before Tauri
//! has started.

mod autostart;
mod entries;
pub(crate) mod flatpak;
mod handlers;
mod instance;
pub(crate) mod links;
pub(crate) mod sandbox;

pub(crate) use entries::PRODUCT_NAME;

use std::path::{Path, PathBuf};
use std::sync::{Mutex, OnceLock};
use moqui_lib::sync::MutexGuard;

use tauri::menu::{CheckMenuItem, Menu, MenuItem, PredefinedMenuItem};
use tauri::{AppHandle, Manager, Url};

/// The app's identifier: `MOQUI_DESKTOP_APP_ID` at build time, for an app of someone's own (docs/Signed-Builds.md; `./moq
/// desktop` gives Tauri the same one), else `identifier` in tauri.conf.json (a test checks they agree). Its config
/// directory, the LaunchAgent label and the handler entry are named by it; it is needed before Tauri reads its config.
pub(crate) const IDENTIFIER: &str = own_or(option_env!("MOQUI_DESKTOP_APP_ID"), "org.moqui.desktop");

/// A build-time setting, or `default` when it is not set or empty.
const fn own_or(set: Option<&'static str>, default: &'static str) -> &'static str {
    match set {
        Some(value) if !value.is_empty() => value,
        _ => default,
    }
}

const AUTOSTART_ITEM: &str = "os-autostart";
const DEFAULT_HANDLER_ITEM: &str = "os-default-handler";

struct State {
    /// The node's `/qapps`, once it listens.
    node: Option<Url>,
    /// The last link opened before the node listened.
    pending: Option<Url>,
    /// The node's runtime directory, for its `.env`.
    runtime: Option<PathBuf>,
    /// The node's `comms@app-root` as its conf has it, once read after it started ([`learn_comms_root`]).
    comms_root: Option<String>,
    /// The single-instance socket of this first instance.
    socket: Option<PathBuf>,
}

static STATE: Mutex<State> = Mutex::new(State {
    node: None,
    pending: None,
    runtime: None,
    comms_root: None,
    socket: None,
});
static APP: OnceLock<AppHandle> = OnceLock::new();

fn state() -> MutexGuard<'static, State> {
    moqui_lib::sync::lock(&STATE)
}

/// The tray items of this module, kept to update them.
struct TrayItems {
    autostart: Option<CheckMenuItem<tauri::DynRuntime>>,
    default_handler: Option<MenuItem<tauri::DynRuntime>>,
}

/// Before Tauri starts, in a Flatpak: whether this launch ends for one with less access ([`flatpak::dropped_host_access`]).
pub(crate) fn starts_again_with_less() -> bool {
    socket_path()
        .as_deref()
        .and_then(Path::parent)
        .is_some_and(flatpak::dropped_host_access)
}

/// Before Tauri starts: whether this launch runs the app. When the app already runs, this hands it the launch's
/// links (it shows its window and opens them) and returns false: the process should exit.
pub(crate) fn single_instance() -> bool {
    let Some(path) = socket_path() else {
        return true;
    };
    let links = links::from_args(std::env::args().skip(1));
    match instance::claim(&path, &links) {
        instance::Claim::Forwarded => {
            eprintln!("moqui-desktop: MR Moqui already runs; it shows its window");
            false
        }
        instance::Claim::First(listener) => {
            state().socket = Some(listener.serve(launched));
            true
        }
        instance::Claim::Alone => true,
    }
}

/// `instance.sock` in the app config directory, where Tauri's `app_config_dir` is, found without Tauri.
fn socket_path() -> Option<PathBuf> {
    let home = PathBuf::from(std::env::var_os("HOME").filter(|home| !home.is_empty())?);
    let config = if cfg!(target_os = "macos") {
        home.join("Library/Application Support")
    } else if cfg!(target_os = "linux") {
        entries::config_home(std::env::var("XDG_CONFIG_HOME").ok().as_deref(), &home)
    } else {
        return None;
    };
    Some(config.join(IDENTIFIER).join("instance.sock"))
}

/// A later launch, with its links.
fn launched(links: Vec<Url>) {
    match APP.get() {
        Some(app) => opened(app, links),
        None => {
            if let Some(link) = links.into_iter().last() {
                state().pending = Some(link);
            }
        }
    }
}

/// In the app's setup: keep the handle, refresh start at login, and open the links of a Linux cold start, which are
/// arguments (macOS sends them as `RunEvent::Opened`).
pub(crate) fn setup(app: &AppHandle) {
    let _ = APP.set(app.clone());
    // a development run must not point the installed app's start at login at itself
    if autostart::SUPPORTED && !tauri::is_dev() {
        autostart::refresh();
    }
    let links = links::from_args(std::env::args().skip(1));
    if !links.is_empty() {
        opened(app, links);
    }
}

/// Links the OS opened with the app (`RunEvent::Opened`, a later launch, a Linux cold start): show the window and go
/// to the node's page for the last one, or keep it until the node listens.
pub(crate) fn opened(app: &AppHandle, links: Vec<Url>) {
    crate::show_main(app);
    // the server's hand-back of an SSO sign-in, to the client
    if let Some(link) = links.iter().rev().find(|link| link.scheme() == links::APP_SCHEME) {
        crate::client::sso_returned(app, link);
        return;
    }
    let Some(link) = links
        .into_iter()
        .rev()
        .find(|link| links::SCHEMES.contains(&link.scheme()))
    else {
        return;
    };
    let node = {
        let mut state = state();
        if state.node.is_none() {
            state.pending = Some(link);
            return;
        }
        state.node.clone()
    };
    if let Some(page) = node.and_then(|node| links::route(&link, &node, &comms_root())) {
        // a client's: the server's Compose and Dialer in the shell (bundled)
        if crate::client::active(app) {
            crate::client::open_page(app, &page);
            return;
        }
        crate::browser::show_app_page(app);
        if let Some(main) = app.get_webview("main") {
            if let Err(err) = main.eval(shell_script(&page, &comms_root())) {
                tracing::warn!("A {}: link did not open: {err}", link.scheme());
            }
        }
    }
}

/// What the app's page runs to go to `page`: a page with the shell goes there through it, as by a link in it, so a call
/// goes on, and to the Comms app of the person and of the suite they are in (`moqui.call.appRoot`) in place of the node's at
/// `comms_root`; any other (the login page) loads it.
pub(crate) fn shell_script(page: &Url, comms_root: &str) -> String {
    format!(
        "((page, root) => {{ if (!window.moqui || !moqui.openLink) return location.assign(page); \
         const url = new URL(page); \
         if (moqui.call && moqui.call.appRoot && url.pathname.startsWith(root + '/')) \
         url.pathname = moqui.call.appRoot() + url.pathname.slice(root.length); \
         moqui.openLink(url.href); }})({}, {})",
        serde_json::json!(page.as_str()),
        serde_json::json!(comms_root.trim().trim_end_matches('/'))
    )
}

/// The file in the app's config directory that says the user was told the app goes on when its window is closed.
const CLOSED_FILE: &str = "closed-told";

/// The main window was closed, which hides it: a notification says once that the app goes on, and how to quit.
pub(crate) fn window_closed(app: &AppHandle) {
    let Ok(dir) = app.path().app_config_dir() else {
        return;
    };
    if sandbox::first_time_of(&dir, CLOSED_FILE) {
        crate::backup::notify(app, "MR Moqui is still running", Some(closed_note()));
    }
}

/// What the notification of [`window_closed`] says: where the tray icon is on this OS.
fn closed_note() -> &'static str {
    if cfg!(target_os = "macos") {
        "Its icon is in the menu bar. Choose Quit there to stop it."
    } else {
        "Its icon is in the system tray. Choose Quit there to stop it."
    }
}

/// Show the node's page at `path` in the main window; its login page comes first when nobody is signed in.
pub(crate) fn open_node_page(app: &AppHandle, path: &str) {
    crate::show_main(app);
    crate::browser::show_app_page(app);
    let Some(mut page) = state().node.clone() else {
        return;
    };
    page.set_path(path);
    page.set_query(None);
    if let Some(main) = app.get_webview("main") {
        if let Err(err) = main.navigate(page.clone()) {
            tracing::warn!("Could not open {page}: {err}");
        }
    }
}

/// Open the Comms app's Chat with `text` to share into a room (the web tab's Share, §3.10): in the shell of a client,
/// in the main window of a node.
pub(crate) fn open_share(app: &AppHandle, text: &str) -> Result<(), String> {
    crate::show_main(app);
    let node = state().node.clone().ok_or("The app is not ready yet")?;
    let page = links::chat_share(&node, &comms_root(), text);
    if crate::client::active(app) {
        crate::client::open_page(app, &page);
        return Ok(());
    }
    // the app's own webview: with web tabs open the main window holds more than one, so it is no webview window
    let main = app.get_webview("main").ok_or("No main window")?;
    main.navigate(page).map_err(|err| err.to_string())
}

/// The app's own scheme handled by this app, before an SSO sign-in sends the browser back to it (Linux AppImages and
/// development runs; a failure is logged).
pub(crate) fn claim_app_scheme() {
    if let Err(err) = handlers::claim_app_scheme() {
        tracing::warn!("{IDENTIFIER}: links may not reach this app: {err}");
    }
}

/// A client of a server has started: links go to its server's Comms app, in an app window, from now on (one opened
/// before waits for the account's shell).
pub(crate) fn client_started() {
    let pending = {
        let mut state = state();
        state.node = Some(crate::client::app_origin());
        state.pending.take()
    };
    if let (Some(link), Some(app)) = (pending, APP.get()) {
        opened(app, vec![link]);
    }
}

/// The node's runtime, once it is chosen.
pub(crate) fn runtime_chosen(runtime: &Path) {
    state().runtime = Some(runtime.to_path_buf());
}

/// The node listens at `qapps` (its `/qapps`): the page the window goes to, which is the page of a link opened
/// before, else `qapps`.
pub(crate) fn node_started(qapps: Url) -> Url {
    let pending = {
        let mut state = state();
        state.node = Some(qapps.clone());
        state.pending.take()
    };
    learn_comms_root();
    pending
        .and_then(|link| links::route(&link, &qapps, &comms_root()))
        .unwrap_or(qapps)
}

/// The file in the app's config directory where an earlier version kept the Comms app's root a node's page reported;
/// deleted, as a page no longer says where the OS's links go (plans/archive/Security-Review.md SEC-CLI-05).
const COMMS_ROOT_FILE: &str = "comms-root";

/// The conf's `comms@app-root` (basic-comms's own element).
const COMMS_ROOT_SETTING: &str = "comms@app-root";

/// Read the node's `comms@app-root` from its conf, on a thread of its own, once it started: in process the running
/// node's (`conf_env::setting`, its overrides included); for the sidecar the runtime's conf merged with its
/// components', as the sidecar reads it. Never a page's: a page of the node could otherwise send the OS's mail and call
/// links anywhere on it, and keep that across runs (SEC-CLI-05).
fn learn_comms_root() {
    if let Some(dir) = APP.get().and_then(|app| app.path().app_config_dir().ok()) {
        let _ = std::fs::remove_file(dir.join(COMMS_ROOT_FILE));
    }
    let Some(runtime) = state().runtime.clone() else {
        return;
    };
    let started = std::thread::Builder::new().name("comms-root".to_string()).spawn(move || {
        let root = conf_comms_root(&runtime);
        if let Some(root) = &root {
            tracing::info!("The OS's mail and call links open in {root}");
        }
        state().comms_root = root;
    });
    if let Err(err) = started {
        tracing::warn!("The Comms app's root is not read from the conf: {err}");
    }
}

/// `comms@app-root` of the node on `runtime`, as its conf has it: the running node's in this process, else the
/// runtime's merged conf; none when neither says, or it is not a Comms app's path.
pub(crate) fn conf_comms_root(runtime: &Path) -> Option<String> {
    let running = moqui_core::context::conf_env::setting(COMMS_ROOT_SETTING);
    let root = if running.is_empty() {
        let framework = moqui_core::context::default_framework_dir(runtime);
        let components = moqui_core::context::discover_components(runtime, &framework)
            .inspect_err(|err| tracing::warn!("The node's components were not read for its Comms app: {err}"))
            .ok()?;
        let dirs: Vec<PathBuf> = components.iter().map(|info| info.location.clone()).collect();
        let merged = match moqui_core::context::merge_component_confs_with(&framework, runtime, &dirs, false) {
            Ok(Some((conf, _))) => Some(conf),
            Ok(None) => moqui_core::context::load_merged_conf_with(&framework, runtime).ok().map(|(conf, _)| conf),
            Err(err) => {
                tracing::warn!("The node's conf was not read for its Comms app: {err}");
                None
            }
        }?;
        moqui_core::context::conf_env::conf_attribute(&merged, COMMS_ROOT_SETTING)
    } else {
        running
    };
    Some(root).filter(|root| crate::bridge::comms_root_valid(root))
}

/// The environment name of the conf's `comms@app-root` (basic-comms's own element), which a node takes as an override.
const COMMS_ROOT_ENV: &str = "moqui_conf__comms__app_root";

/// The Comms app's root: a client's server's; else `comms@app-root` as the environment, the node's conf or the
/// runtime's `.env` sets it; else BasicComms (which a node with BOSS still serves).
fn comms_root() -> String {
    // a client's: its server's, as its client config says
    if let Some(root) = APP.get().and_then(crate::client::comms_root) {
        return root;
    }
    let own = moqui_lib::env::get_prop_or_env(COMMS_ROOT_ENV);
    if !own.trim().is_empty() {
        return own;
    }
    if let Some(root) = state().comms_root.clone() {
        return root;
    }
    let runtime = state().runtime.clone();
    runtime
        .and_then(|runtime| std::fs::read_to_string(runtime.join(".env")).ok())
        .and_then(|text| {
            moqui_lib::env::parse_dotenv(&text)
                .into_iter()
                .rev()
                .find(|(key, _)| key.eq_ignore_ascii_case(COMMS_ROOT_ENV))
                .map(|(_, value)| value)
        })
        .unwrap_or_else(|| links::DEFAULT_COMMS_ROOT.to_string())
}

/// The app quits: give up the single-instance socket, so a restart's new process is the first.
pub(crate) fn exit() {
    if let Some(path) = state().socket.take() {
        instance::release(&path);
    }
}

/// Add this module's tray items, "Start at login" and "Make default for email and calls", before the menu's last item
/// (Quit), on an OS that has them.
pub(crate) fn add_tray_items(app: &AppHandle, menu: &Menu<tauri::DynRuntime>) -> tauri::Result<()> {
    let autostart = if autostart::SUPPORTED {
        Some(CheckMenuItem::with_id(
            app,
            AUTOSTART_ITEM,
            "Start at login",
            true,
            autostart::enabled(),
            None::<&str>,
        )?)
    } else {
        None
    };
    let default_handler = if handlers::supported() {
        Some(MenuItem::with_id(
            app,
            DEFAULT_HANDLER_ITEM,
            "Make default for email and calls",
            true,
            None::<&str>,
        )?)
    } else {
        None
    };
    if autostart.is_some() || default_handler.is_some() {
        let separator = PredefinedMenuItem::separator(app)?;
        let mut items: Vec<&dyn tauri::menu::IsMenuItem<_>> = vec![&separator];
        if let Some(item) = &autostart {
            items.push(item);
        }
        if let Some(item) = &default_handler {
            items.push(item);
        }
        let position = menu.items()?.len().saturating_sub(1);
        menu.insert_items(&items, position)?;
    }
    app.manage(TrayItems {
        autostart,
        default_handler,
    });
    Ok(())
}

/// A tray menu event; whether it was one of this module's items.
pub(crate) fn on_menu_event(app: &AppHandle, id: &str) -> bool {
    match id {
        AUTOSTART_ITEM => {
            let app = app.clone();
            // in a Flatpak the desktop may ask the person first: not on the event loop
            std::thread::spawn(move || {
                let on = !autostart::enabled();
                if let Err(err) = autostart::set_enabled(on) {
                    tracing::error!("Could not turn start at login {}: {err}", if on { "on" } else { "off" });
                }
                if let Some(items) = app.try_state::<TrayItems>() {
                    if let Some(item) = &items.autostart {
                        let _ = item.set_checked(autostart::enabled());
                    }
                }
            });
            true
        }
        DEFAULT_HANDLER_ITEM => {
            let app = app.clone();
            // LaunchServices may ask the user, and xdg-mime runs a process: not on the event loop
            std::thread::spawn(move || match handlers::make_default() {
                Ok(()) => {
                    if let Some(items) = app.try_state::<TrayItems>() {
                        if let Some(item) = &items.default_handler {
                            let _ = item.set_text("Default for email and calls: set");
                        }
                    }
                }
                Err(err) => tracing::error!("Could not make MR Moqui the default for email and calls: {err}"),
            });
            true
        }
        _ => false,
    }
}

#[cfg(test)]
#[path = "tests.rs"]
mod tests;
