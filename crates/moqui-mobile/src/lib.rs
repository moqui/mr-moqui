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

//! The mobile app (plans/archive/Mobile-Desktop.md MD6, MT1): the client of a remote server, as the desktop app's client mode
//! (MD3 to MD5), on Tauri with the wry runtime (Android's WebView). Its core is `moqui_client`; the commands and the
//! schemes' answer are `moqui_client_tauri`'s, shared with the desktop; what is the phone's is here:
//!
//! - [`host`]: one webview that shows the bundled shell or a page of the server, and the command set checked by the
//!   page as the boundary between them.
//! - [`scheme`]: the shell's files embedded in the app, and what Android's WebView needs of the schemes (no request
//!   bodies, no redirect status).
//! - [`keystore`]: the device keys sealed by the Android Keystore (`KeyVault.kt`), in the app's private files.
//! - [`commands`]: the way back to the shell, a notification, a link outside the app.
//! - The `<client-conf>` of the build (`client-conf.xml`, read at build time), the stores under the app's data
//!   directory, the SSO hand-back (`org.moqui.mobile:/sso`, an intent filter), and the lifecycle: the mirror stops when
//!   the app is paused and starts again when it resumes; the outbox's sender runs while the process does, and in the
//!   background a WorkManager job (`FlushWorker.kt`) sends it for a bounded time ([`native::flush_background`]).
//! - [`calls`] and [`native`]: the incoming call on a locked phone (MT2), shown by the native code
//!   (`gen/android/.../CallManager.kt`) with the media in the webview: an Answer's deep link opens the call in the
//!   shell, a Decline and the push token's registration go to the server from Rust with no webview.
//! - [`dial`]: the phone's dialer and Contacts calling a number through the app's calling account, which the app's
//!   Dialer places (plans/archive/Comms-Messaging.md §9.1).
//! - [`contacts`]: the server's contact books synced into the phone's contacts by an Android sync adapter, its network
//!   part in `moqui_client::carddav` (plans/archive/Comms-Messaging2.md §4).
//! - [`sim`] and [`screening`]: the phone APK's plugins (features `sim-sms` and `sim-dialer`, `phone` both;
//!   plans/archive/Comms-Messaging2.md §2, §3), the host they ask of the app, the shell's `sim_*` commands' work, their pushes
//!   and the `/sim` link; and the phone's copy of the Blocked list they screen by.
//! - [`autofill`] and [`passkey`]: the vault's sign-ins and passkeys to other apps and browsers, by Android's autofill
//!   service and, from Android 14, its Credential Manager (plans/archive/Autofill-Tools.md §3.12, §3.13).
//! - [`speech`]: dictation and reading aloud on the phone (plans/archive/Machine-Learning.md §2.10, M9; feature `speech`, off by
//!   default until the APK's size is judged, D40): the framework's model scripts staged from the app's files, the
//!   engine on the CPU while the app is in front.

#[cfg(target_os = "android")]
mod android;
mod autofill;
mod calls;
mod commands;
mod contacts;
mod dial;
mod download;
mod download_ask;
mod host;
mod join;
mod keystore;
mod links;
mod location;
mod media;
mod native;
mod passkey;
mod push;
mod radio;
mod scheme;
mod screen;
mod screening;
mod share;
#[cfg_attr(not(target_os = "android"), allow(dead_code))]
mod signin;
mod sim;
#[cfg(feature = "speech")]
mod speech;
#[cfg(not(feature = "speech"))]
#[path = "speech_off.rs"]
mod speech;
mod web;

use std::borrow::Cow;
use std::sync::Arc;

use moqui_client::app::ClientHost;
use moqui_client::assets::Assets;
use moqui_client_tauri::{ClientState, ShellHost, APP_SCHEME, SHELL_ORIGIN, SHELL_SCHEME};
use tauri::utils::assets::{AssetKey, AssetsIter, CspHash};
use tauri::webview::PageLoadEvent;
use tauri::{AppHandle, Manager, RunEvent, Url, WebviewUrl, WebviewWindowBuilder, WindowEvent};

use crate::host::{goes, Goes, MobileHost, MAIN};

/// The client's settings of this build: `<client-conf>`, read at build time (`client-conf.xml`, or the file
/// `MOQUI_CLIENT_CONF` names: build.rs).
const CLIENT_CONF: &str = include_str!(env!("MOQUI_CLIENT_CONF_FILE"));

/// The libraries the shell may load (the desktop's `shell/libs.txt`, staged with it).
const SHELL_LIBS: &str = include_str!("../../moqui-desktop/shell/libs.txt");

/// The page bridge, the one webview's initialization script.
const BRIDGE: &str = include_str!("bridge.js");

/// No assets for Tauri's own origin: the shell's files are the `moqui-shell` scheme's ([`scheme::EmbeddedShell`]).
struct NoAssets;

impl tauri::Assets<tauri::DynRuntime> for NoAssets {
    fn get(&self, _key: &AssetKey) -> Option<Cow<'_, [u8]>> {
        None
    }

    fn iter(&self) -> Box<AssetsIter<'_>> {
        Box::new(std::iter::empty())
    }

    fn csp_hashes(&self, _html_path: &AssetKey) -> Box<dyn Iterator<Item = CspHash<'_>> + '_> {
        Box::new(std::iter::empty())
    }
}

#[cfg_attr(mobile, tauri::mobile_entry_point)]
pub fn run() {
    init_logging();
    let mut context = tauri::generate_context!();
    let files = context.set_assets(Box::new(NoAssets));
    let mut files = Some(files);
    let built = tauri::Builder::default()
        .runtime(tauri_runtime_wry::Wry::default())
        .plugin(tauri_plugin_notification::init())
        .register_asynchronous_uri_scheme_protocol(SHELL_SCHEME, scheme::shell)
        .register_asynchronous_uri_scheme_protocol(APP_SCHEME, scheme::app)
        .invoke_handler(tauri::generate_handler![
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
            moqui_client_tauri::client_sso_providers,
            moqui_client_tauri::client_sso_start,
            moqui_client_tauri::client_sso_cancel,
            moqui_client_tauri::socket_open,
            moqui_client_tauri::socket_send,
            moqui_client_tauri::socket_close,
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
            moqui_client_tauri::speech_models,
            scheme::scheme_fetch,
            download::download_url,
            download::download_blob,
            commands::client_show_shell,
            commands::open_in_shell,
            commands::notify,
            commands::notify_clear,
            commands::chat_room_shown,
            commands::push_check,
            commands::push_check_fix,
            commands::push_test,
            commands::open_external,
            commands::share_text,
            commands::open_link_settings,
            commands::call_state,
            commands::call_take_answer,
            commands::call_audio,
            commands::call_audio_route,
            commands::secure_screen,
            commands::screen_start,
            commands::screen_offer,
            commands::screen_key,
            commands::screen_answer,
            commands::screen_remote_offer,
            commands::screen_stop,
            commands::screen_status,
            commands::calendar_insert,
            commands::call_dial_account,
            commands::call_dial_choice,
            commands::call_dial_from,
            commands::contacts_search,
            commands::contact_names,
            commands::contact_photos,
            commands::contacts_sync_state,
            commands::contacts_sync_enable,
            commands::contacts_sync_disable,
            commands::location_allow,
            commands::location_share_start,
            commands::location_share_extended,
            commands::location_share_stop,
            commands::location_share_status,
            commands::web_request,
            commands::overture_read,
            commands::media_session,
            commands::fullscreen_orientation,
            commands::call_status,
            commands::opened_links,
            commands::site_sign_in,
            commands::share_send,
            commands::sim_state,
            commands::sim_role_request,
            commands::sim_sync_set,
            commands::sim_import,
            commands::sim_lines,
            commands::sim_threads,
            commands::sim_thread,
            commands::sim_send,
            commands::sim_read,
            commands::sim_delete,
            commands::sim_dial,
            commands::sim_call_log
        ])
        .setup(move |app| {
            let embedded = files.take().ok_or("the app was set up twice")?;
            start(app.handle(), embedded)?;
            check_release(app.handle());
            Ok(())
        })
        .build(context);
    match built {
        Ok(app) => app.run(on_event),
        Err(err) => log::error!("The app did not start: {err}"),
    }
}

/// Logcat, under the tag moqui-mobile: from the app's start, or from the native code's (a push with no activity).
pub(crate) fn init_logging() {
    #[cfg(target_os = "android")]
    android_logger::init_once(
        android_logger::Config::default()
            .with_max_level(log::LevelFilter::Info)
            .with_tag("moqui-mobile"),
    );
}

/// Start the client: the TLS verifier, the keys, the store under the app's data directory, the shell's webview, and the
/// key renewal and the outbox's sender.
fn start(app: &AppHandle, files: Box<dyn tauri::Assets<tauri::DynRuntime>>) -> Result<(), Box<dyn std::error::Error>> {
    let network = network_ready();
    let data = app.path().app_data_dir()?;
    let dir = data.join("client");
    // the process's one client: a push that started the process may have made it already
    let core = native::core_in(&dir)?;
    // the phone APK's plugins on it (Native.init gave them theirs when the native code came first)
    sim::install(&dir);
    // the vault's device memory keys, in the Keystore key that needs the phone's lock (V5)
    keystore::set_vault_memory_keys(&core, &dir);
    let host = Arc::new(MobileHost::new(app.clone(), network, dir.clone()));
    *moqui_lib::sync::lock(&host.client) = Some(Arc::clone(&core));
    let client_host: Arc<dyn ClientHost> = host.clone();
    // a background send (WorkManager) tells the pages too
    native::set_app_host(Arc::clone(&client_host));
    let shell_host: Arc<dyn ShellHost> = host.clone();
    // speech on this device, in a build with it: the model scripts among the shell's files, written where the engine
    // reads them; nothing loads or downloads until the shell asks
    speech::install(app, files.as_ref(), &data);
    let shell = scheme::EmbeddedShell {
        layout: Assets::embedded(SHELL_LIBS),
        files,
    };
    app.manage(ClientState::new(
        Arc::clone(&core),
        Arc::clone(&client_host),
        shell_host,
        Box::new(shell),
    ));
    app.manage(Arc::clone(&host));
    // a tap on a page's notification (`notify`): its link in the shell (plans/archive/Comms-Messaging.md §7.5), when the app
    // signed it for the current account; the activity is exported, so any app can send a tap's intent (SEC-CLI-88)
    #[cfg(mobile)]
    {
        use tauri_plugin_notification::NotificationExt;
        let tapped = app.clone();
        let listened = app.notification().on_action(move |performed| {
            let extra = |name: &str| -> Option<String> {
                performed
                    .notification()
                    .and_then(|notification| notification.extra().get(name))
                    .and_then(serde_json::Value::as_str)
                    .map(str::to_string)
            };
            let (link, account, sig) = (extra("link"), extra("account"), extra("sig"));
            commands::notification_opened(&tapped, link.as_deref(), account.as_deref(), sig.as_deref());
        });
        if let Err(err) = listened {
            log::warn!("The taps of the page's notifications are not followed: {err}");
        }
    }
    native::set_host(&host);
    // the calls of a process Android ended, which nothing could leave then: left now, so the others hear it, before the
    // new page may go back to one
    if network && host.legs(|legs| legs.any_lost()) {
        let left_dir = dir.clone();
        std::thread::spawn(move || log::info!("Calls of the last process: {}", native::leave_lost(&left_dir)));
    }
    // the accounts that call from the phone's dialer: only those still signed in (a key revoked elsewhere)
    host.prune_dial_accounts(&native::signed_in_ids(&core));
    // a call link that came before the host was made (a cold start's Answer), and a number from the phone's dialer
    if let Some(link) = moqui_lib::sync::lock(&EARLY_CALL).take() {
        let early = Arc::clone(&host);
        std::thread::spawn(move || early.open_call(&link));
    }
    if let Some(number) = moqui_lib::sync::lock(&EARLY_DIAL).take() {
        let early = Arc::clone(&host);
        std::thread::spawn(move || early.open_dial(&number));
    }
    if let Some(compose) = moqui_lib::sync::lock(&EARLY_SIM).take() {
        let early = Arc::clone(&host);
        std::thread::spawn(move || open_compose(&early, &compose));
    }
    // the LAN path's DNS-SD browse (plans/archive/Chat-Mesh.md §4.8): Android delivers multicast only under a multicast
    // lock
    #[cfg(target_os = "android")]
    if !moqui_client::lan::set_multicast_hold(Box::new(android::lan_multicast_hold)) {
        log::debug!("LAN: the multicast hold was set already");
    }
    // the local network, which Android 17 opens to the app only once the person allowed it (LocalNetwork.kt)
    #[cfg(target_os = "android")]
    if !moqui_client::local_network::set_ask(Box::new(android::local_network_ask)) {
        log::debug!("The local network's ask was set already");
    }
    core.warm();
    shell_webview(app, &host)?;
    moqui_client::vault::start(&core);
    // each account's mesh radio (plans/archive/Chat-Mesh.md §4.7, CM10): USB and Bluetooth through the shell's own
    // links, Wi-Fi on the client's; a path to the server when IP cannot reach it, so started with or without the
    // network
    moqui_client::mesh::set_host_radios(&core, Arc::new(radio::PhoneRadios));
    moqui_client::mesh::start(&core, &client_host);
    if network {
        moqui_client::renewal::start(&core, &client_host);
        moqui_client::sync::flush::start(&core, &client_host);
        // the push token with any account it is not registered with yet (a token that came while no one was signed in)
        let (push_core, push_dir) = (Arc::clone(&core), dir.clone());
        if let Err(err) = std::thread::Builder::new()
            .name("push-register".to_string())
            .spawn(move || native::register_or_retry(&push_core, &push_dir, None))
        {
            log::warn!("Push: the registration did not start: {err}");
        }
    }
    log::info!(
        "moqui-mobile: the client started in {}, as \"{}\"",
        dir.display(),
        device_name()
    );
    Ok(())
}

/// The TLS verifier set up (Android's trust manager), so requests may be made; a failure is logged, and the app runs
/// with what its store keeps, making no request.
fn network_ready() -> bool {
    #[cfg(target_os = "android")]
    if let Err(err) = android::init_verifier() {
        log::error!("The TLS verifier did not start; the app makes no requests: {err}");
        return false;
    }
    true
}

/// The one webview, on the shell.
fn shell_webview(app: &AppHandle, host: &Arc<MobileHost>) -> tauri::Result<()> {
    let navigation_host = Arc::clone(host);
    let load_host = Arc::clone(host);
    let name = serde_json::to_string(&device_name()).unwrap_or_else(|_| "\"\"".to_string());
    let script = format!("window.__moquiDeviceName = {name};\n{BRIDGE}");
    // the webview's first load is the host's own showing of the shell; a later one's (the activity made again) is told
    // by the activity (`Native.webViewMade`)
    host.page.webview_made();
    WebviewWindowBuilder::new(
        app,
        MAIN,
        WebviewUrl::External(moqui_client_tauri::shell_url(None, None)),
    )
    .title("MR Moqui")
    .initialization_script(script)
    .on_navigation(move |url| navigation(&navigation_host, url))
    .on_page_load(move |window, payload| match payload.event() {
        PageLoadEvent::Started => {
            // any new document (a reload, the webview's own Back, a renderer gone and loaded again, not a pushState or
            // a hash): the calls the page joined end with it
            load_host.page_gone(None);
            load_host.page.started(payload.url());
            if load_host.fresh.started(payload.url()) {
                clear_history(&window);
            }
            if let Some(core) = moqui_lib::sync::lock(&load_host.client).clone() {
                core.sockets().close_for(MAIN);
            }
        }
        PageLoadEvent::Finished => {
            if payload.url().origin().ascii_serialization() == SHELL_ORIGIN {
                load_host.shell_loaded(payload.url());
                log::info!("moqui-mobile: the shell loaded");
            }
        }
    })
    .build()?;
    Ok(())
}

/// The webview's history before its page goes (`WebView.clearHistory`), so Back at the page leaves the app
/// ([`host::FreshLoad`]).
fn clear_history(window: &tauri::WebviewWindow) {
    #[cfg(target_os = "android")]
    let cleared = window.with_webview(|webview| {
        let Some(webview) = webview.downcast_ref::<tauri_runtime_wry::Webview>() else {
            log::warn!("The webview's history was not cleared: not a wry webview");
            return;
        };
        webview.jni_handle().exec(|env, _activity, webview| {
            if let Err(err) = env.call_method(webview, "clearHistory", "()V", &[]) {
                log::warn!("The webview's history was not cleared: {err}");
            }
        });
    });
    #[cfg(not(target_os = "android"))]
    let cleared: tauri::Result<()> = {
        let _ = window;
        Ok(())
    };
    if let Err(err) = cleared {
        log::warn!("The webview's history was not cleared: {err}");
    }
}

/// A navigation the page starts (a link, `location`): the shell's page and the server's pages stay in the webview, a
/// server path on the shell's origin goes to the app origin, and the web opens outside.
fn navigation(host: &Arc<MobileHost>, url: &Url) -> bool {
    let app_ready = host.page_storage_ready() && host.signed_in().is_some();
    match goes(url, host.page.from().as_deref(), app_ready) {
        Goes::Here => {
            host.page.navigating(Some(url));
            true
        }
        Goes::AppPage => {
            let path = match url.query() {
                Some(query) => format!("{}?{query}", url.path()),
                None => url.path().to_string(),
            };
            // not from inside the webview's own callback
            let host = Arc::clone(host);
            std::thread::spawn(move || {
                if let Err(err) = host.open_remote(&path) {
                    // the error may name the path again, its query with it
                    log::warn!("Could not open {}: {}", without_query(&path), without_query(&err));
                }
            });
            false
        }
        Goes::Outside => {
            open_externally(url);
            false
        }
        Goes::Nowhere => {
            log::warn!("Navigation refused: {}", url_for_log(url));
            false
        }
    }
}

/// What a log line names of `url`: its scheme and host, never its user, path or query. Logcat is read by adb and bug
/// reports, and a share link's token or a query value may be in the rest (SEC-CLI-112).
fn url_for_log(url: &Url) -> String {
    match url.host_str() {
        Some(host) => format!("{}://{host}", url.scheme()),
        None => format!("{}:", url.scheme()),
    }
}

/// `text` (a server path, or an error naming one) up to its query, for a log line (SEC-CLI-112).
fn without_query(text: &str) -> &str {
    text.split_once('?').map_or(text, |(before, _)| before)
}

/// A call link taken before the app's host was made, opened once it is.
static EARLY_CALL: std::sync::Mutex<Option<calls::CallLink>> = std::sync::Mutex::new(None);

/// A call link the native code made: opened by the host, off the main thread, or kept until the host is made.
fn opened_call(app: &AppHandle, link: calls::CallLink) {
    match app.try_state::<Arc<MobileHost>>() {
        Some(host) => {
            let host = Arc::clone(&host);
            std::thread::spawn(move || host.open_call(&link));
        }
        None => *moqui_lib::sync::lock(&EARLY_CALL) = Some(link),
    }
}

/// A number from the phone's dialer taken before the app's host was made, opened once it is.
static EARLY_DIAL: std::sync::Mutex<Option<String>> = std::sync::Mutex::new(None);

/// A number the phone's dialer handed over (plans/archive/Comms-Messaging.md §9.1): the Dialer shows it, off the main thread,
/// or it is kept until the host is made.
fn opened_dial(app: &AppHandle, number: String) {
    match app.try_state::<Arc<MobileHost>>() {
        Some(host) => {
            let host = Arc::clone(&host);
            std::thread::spawn(move || host.open_dial(&number));
        }
        None => *moqui_lib::sync::lock(&EARLY_DIAL) = Some(number),
    }
}

/// A compose from the SIM texts' plugin taken before the app's host was made, opened once it is.
static EARLY_SIM: std::sync::Mutex<Option<serde_json::Value>> = std::sync::Mutex::new(None);

/// A compose the SIM texts' plugin handed over (plans/archive/Comms-Messaging2.md §2, `SimComposeActivity`): the current
/// account's Chat with its numbers and text, off the main thread, or kept until the host is made.
fn opened_sim(app: &AppHandle, compose: serde_json::Value) {
    match app.try_state::<Arc<MobileHost>>() {
        Some(host) => {
            let host = Arc::clone(&host);
            std::thread::spawn(move || open_compose(&host, &compose));
        }
        None => *moqui_lib::sync::lock(&EARLY_SIM) = Some(compose),
    }
}

/// The current account's Chat with a compose's numbers and text ([`sim::compose_path`]); with no account signed in
/// there is no Chat of the SIM alone, so nothing opens.
fn open_compose(host: &MobileHost, compose: &serde_json::Value) {
    let (Some(account), Ok(state)) = (host.signed_in(), moqui_client_tauri::state(&host.app)) else {
        log::warn!("moqui-mobile: a compose from the phone, with no account signed in: not shown");
        return;
    };
    match sim::compose_path(&state.core.comms_root_of(&account), compose) {
        Some(path) => host.open_shell_path(&path),
        None => log::warn!("moqui-mobile: a compose from the phone that is not one is refused"),
    }
}

/// The app's events: the SSO hand-back, and the lifecycle.
// on the desktop host, where tests build it, the mobile-only arms are gone and clippy would have the match collapsed
#[cfg_attr(not(mobile), allow(clippy::collapsible_match))]
fn on_event(app: &AppHandle, event: RunEvent) {
    match event {
        RunEvent::Opened { urls } => {
            for url in urls {
                if url.scheme() == "org.moqui.mobile" && url.path() == "/sso" {
                    moqui_client_tauri::commands::sso_returned(app, &url);
                } else if calls::is_room_link(&url) {
                    // the activity is exported, so any app may send a room link: only one this app signed (a
                    // notification's) opens a room
                    match app.try_state::<Arc<MobileHost>>() {
                        Some(host) => {
                            let host = Arc::clone(&host);
                            std::thread::spawn(move || host.open_room_link(&url));
                        }
                        None => log::info!("A room link before the app was set up: the shell opens as it is"),
                    }
                } else if join::is_join_link(&url) {
                    // a room's invite link from its join page (plans/archive/Comms-Messaging.md §18.3 phase 17): only a page of a
                    // server the app has an account on opens, where the person presses Join
                    match (join::join_link_of(&url), app.try_state::<Arc<MobileHost>>()) {
                        (Some((host, token)), Some(state)) => {
                            let state = Arc::clone(&state);
                            std::thread::spawn(move || state.open_join_link(&host, &token));
                        }
                        (None, _) => log::warn!("A join link that is not one is refused"),
                        (_, None) => log::info!("A join link before the app was set up: the shell opens as it is"),
                    }
                } else if calls::is_call_link(&url) {
                    // the activity is exported, so any app may send a call link: only one the native code made for
                    // the user's Answer or Hang up (its nonce, taken once) is taken
                    match calls::link_of(&url).and_then(|(id, nonce)| native::take_link(&nonce, &id)) {
                        Some(link) => opened_call(app, link),
                        None => log::warn!("A call link the app did not make is refused"),
                    }
                } else if dial::is_dial_link(&url) {
                    // as a call link: only a number the native code handed over (its nonce, taken once) is called
                    match dial::nonce_of(&url).and_then(|nonce| native::take_dial_link(&nonce)) {
                        Some(number) => opened_dial(app, number),
                        None => log::warn!("A dial link the app did not make is refused"),
                    }
                } else if sim::is_sim_link(&url) {
                    // as a dial link: only a compose the SIM texts' plugin handed over (its nonce, taken once) opens
                    match sim::nonce_of(&url).and_then(|nonce| sim::take_link(&nonce)) {
                        Some(compose) => opened_sim(app, compose),
                        None => log::warn!("A SIM link the app did not make is refused"),
                    }
                } else if links::opened(&url) {
                    // a web link to one of the build's hosts (src/links.rs): kept for the server page, which is told
                    match app.try_state::<Arc<MobileHost>>() {
                        Some(host) => host.tell_app_page(links::TELL_SCRIPT),
                        None => log::info!("A web link before the app was set up: kept for the page"),
                    }
                } else {
                    log::warn!("A link the app does not take: {}", url.scheme());
                }
            }
        }
        RunEvent::WindowEvent { label, event, .. } if label == MAIN => match event {
            #[cfg(mobile)]
            WindowEvent::Suspended => paused(app),
            #[cfg(mobile)]
            WindowEvent::Resumed => resumed(app),
            // the activity ended (back out of the app): the client stops and the process ends with it, so the next
            // start, which runs the setup again, recovers from the store; a process Android kept cached would have a
            // stopped client and no webview for a new activity. An activity made again (a configuration change it does
            // not handle) keeps both.
            WindowEvent::Destroyed => {
                if activity_ended_for_good() && call_busy() {
                    // a ring, a call or a decline still being sent: the process stays for it (the native code's)
                    log::info!("moqui-mobile: the activity ended during a call; the process stays for it");
                } else if activity_ended_for_good() {
                    shut_down(app, "the activity ended");
                    // ended at once, with no C or C++ static destructors run: an exit ran them while the WebView's
                    // render threads still used them, and a swipe from the recent apps ended in a native crash
                    #[cfg(target_os = "android")]
                    if let Err(err) = android::end_process() {
                        log::warn!("moqui-mobile: the process was not ended at once ({err}); it exits");
                    }
                    app.exit(0);
                } else {
                    log::info!("moqui-mobile: the activity is made again; the client goes on");
                }
            }
            _ => {}
        },
        RunEvent::Exit => shut_down(app, "the app exits"),
        _ => {}
    }
}

/// Whether the native code has a call or a decline under way.
fn call_busy() -> bool {
    #[cfg(target_os = "android")]
    return android::call_busy();
    #[cfg(not(target_os = "android"))]
    false
}

/// Whether the activity ended for good (it finished), rather than being made again.
fn activity_ended_for_good() -> bool {
    #[cfg(target_os = "android")]
    return android::activity_ended_for_good();
    #[cfg(not(target_os = "android"))]
    true
}

/// End the client's threads and sockets; what is unsent stays in the store for the next start.
fn shut_down(app: &AppHandle, why: &str) {
    native::process_ending();
    if let Ok(state) = moqui_client_tauri::state(app) {
        if !state.core.is_stopped() {
            state.core.shutdown();
            log::info!("moqui-mobile: {why}, the client stopped");
        }
    }
    // speech on the device after the client, whose store and outbox matter more: a download stops where it is (kept
    // for a resume) and the engine ends (in the background it already has, so this seldom waits)
    moqui_client_tauri::speech::shutdown(app);
}

/// The app went to the background: the mirror stops (a run in progress at its next request) and the device's speech
/// models unload; the store, the sockets and the outbox's sender stay while Android keeps the process.
#[cfg_attr(not(mobile), allow(dead_code))]
fn paused(app: &AppHandle) {
    if let Ok(state) = moqui_client_tauri::state(app) {
        state.core.mirror().cancel();
        log::info!("moqui-mobile: paused, the mirror stopped");
    }
    // the device's speech models run only while the app is in front
    speech::set_foreground(app, false);
}

/// The app came back: the mirror reads ahead again for the shell's account, the outbox goes, and the device's speech
/// may run again.
#[cfg_attr(not(mobile), allow(dead_code))]
fn resumed(app: &AppHandle) {
    speech::set_foreground(app, true);
    let (Ok(state), Some(host)) = (moqui_client_tauri::state(app), app.try_state::<Arc<MobileHost>>()) else {
        return;
    };
    state.core.flusher().wake();
    if let (true, Some(id)) = (host.is_shell(MAIN) && host.network_ready(), host.signed_in()) {
        moqui_client::sync::mirror::start(&state.core, &state.host, &id);
    }
    log::info!("moqui-mobile: resumed");
    check_release(app);
}

/// The daily release check (plans/Release-Checks.md §2.3, `moqui_client_tauri::release`), when it is due, on a thread
/// of its own: a newer release is said once in a notification, and the account menu's Updates shows it with its page.
/// Without the notification permission nothing is shown, and nothing asks for it.
fn check_release(app: &AppHandle) {
    let app = app.clone();
    let spawned = std::thread::Builder::new().name("release-check".to_string()).spawn(move || {
        let Some(report) = moqui_client_tauri::release::check_if_due(&app) else {
            return;
        };
        let Some(latest) = report.latest.filter(|_| report.notify) else {
            return;
        };
        use tauri_plugin_notification::{NotificationExt, PermissionState};
        let notification = app.notification();
        if notification
            .permission_state()
            .is_ok_and(|state| state != PermissionState::Granted)
        {
            log::info!("MR Moqui {latest} is available; notifications are off, so the account menu says it");
            return;
        }
        let shown = notification
            .builder()
            .title(format!("MR Moqui {latest} is available"))
            .body("See Updates in the account menu for its release page.")
            .show();
        if let Err(err) = shown {
            log::info!("The release notice was not shown: {err}");
        }
    });
    if let Err(err) = spawned {
        log::error!("The release check did not start: {err}");
    }
}

/// Open `url` outside the app (the system browser, a mail or phone app).
pub(crate) fn open_externally(url: &Url) {
    if let Err(err) = try_open_externally(url) {
        log::error!("{} was not opened: {err}", url.scheme());
    }
}

/// Open `url` outside the app, or the reason it did not open (on Android: no app opens it).
pub(crate) fn try_open_externally(url: &Url) -> Result<(), String> {
    #[cfg(target_os = "android")]
    return android::open_url(url.as_str()).map_err(|err| {
        if err.contains("ActivityNotFound") || err.contains("Java exception") {
            "No app on this phone opens it".to_string()
        } else {
            err
        }
    });
    #[cfg(not(target_os = "android"))]
    {
        log::info!("Not opened outside the app on this platform: {url}");
        Ok(())
    }
}

/// The name of this device in the user's device list and of the shell's chat crypto device.
pub(crate) fn device_name() -> String {
    static NAME: std::sync::OnceLock<String> = std::sync::OnceLock::new();
    NAME.get_or_init(|| {
        #[cfg(target_os = "android")]
        let model = android::device_model()
            .inspect_err(|err| log::warn!("The phone's model was not read: {err}"))
            .ok();
        #[cfg(not(target_os = "android"))]
        let model: Option<String> = None;
        named_device(model.as_deref())
    })
    .clone()
}

/// "MR Moqui on <model>", or on Android when the model is not known.
fn named_device(model: Option<&str>) -> String {
    let model: String = model
        .unwrap_or("")
        .chars()
        .filter(|c| !c.is_control())
        .take(60)
        .collect();
    let model = model.trim();
    if model.is_empty() {
        "MR Moqui on Android".to_string()
    } else {
        format!("MR Moqui on {model}")
    }
}

/// The `<client-conf>` element of [`CLIENT_CONF`], past its comment.
fn client_conf_element() -> &'static str {
    CLIENT_CONF
        .find("<client-conf")
        .map_or(CLIENT_CONF, |at| CLIENT_CONF[at..].trim())
}

#[cfg(test)]
#[path = "lib_tests.rs"]
mod tests;
