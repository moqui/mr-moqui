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

//! The Tauri glue of the client of a remote server that the desktop app (on CEF) and the mobile app (on wry) share
//! (plans/archive/Mobile-Desktop.md §4 configuration 3, MD3, MD4 and MD6): what needs Tauri but no webview runtime and no
//! window layout. Tauri 3 runs its apps on a type-erased runtime (`tauri::DynRuntime`), so these commands and handlers
//! are the same for both apps.
//!
//! - [`ClientState`], managed on the app: the client's core (`moqui_client::app::Client`), the app as its
//!   [`ClientHost`], what the app does with its pages ([`ShellHost`]), the shell's files ([`ShellFiles`]), and what
//!   the shell's commands keep between calls (an SSO sign-in waiting, a link kept for the shell, a notice).
//! - [`scheme`]: the two app schemes' answer: the shell's files, and the rest forwarded to the account's server with
//!   its key, kept in the store and answered from it offline (`moqui_client::offline`).
//! - [`commands`]: the shell's commands (the accounts, sign-in and SSO, sign-out), [`outbox`]: the outbox and drafts,
//!   [`sockets`]: the sockets of a page whose sockets are all the server's (the mobile app; the desktop app has its
//!   own, with the node's in process).
//! - [`packages`]: the offline map packages' commands (plans/archive/Maps-Offline.md §2.4); their files are the schemes'.
//! - [`speech`]: dictation and reading aloud on the device (plans/archive/Machine-Learning.md §2.10, M9): the shell's
//!   `speech_transcribe`, `speech_speak` (and `speech_speak_stream`, `speech_speak_stop`) and `speech_models`, on `moqui_client::speech` with the `speech` feature, and
//!   answering that the build has none without it.
//! - [`sign_in_ask`]: a page's ask for its account's sign-in (`moquiDesktop.requireSignIn`).
//! - [`vault`]: the page's vault, the module run natively for it (`moquiDesktop.vault`, plans/archive/Vault-Instances.md V5).
//! - [`mesh`]: the account's mesh radio (plans/archive/Chat-Mesh.md §4.7): the shell's setting, link and status, and
//!   what came by it for the pages; [`lan`]: the account's local addresses entered for a routed network (§4.8).
//!
//! The commands are `pub` at the crate root, where `tauri::command` puts the macros `generate_handler!` looks for, so an
//! app lists them as `moqui_client_tauri::client_state`.

pub mod commands;
pub mod lan;
pub mod mesh;
pub mod outbox;
pub mod packages;
pub mod release;
pub mod scheme;
pub mod shell_load;
pub mod sign_in_ask;
pub mod sockets;
#[cfg(feature = "speech")]
pub mod speech;
#[cfg(not(feature = "speech"))]
#[path = "speech_off.rs"]
pub mod speech;
pub mod vault;

use std::collections::HashMap;
use std::sync::atomic::AtomicBool;
use std::sync::{Arc, Mutex};

use moqui_client::account::Account;
use moqui_client::app::{Client, ClientHost};
use moqui_client::assets::{Asset, Assets};
use moqui_client::conf::DeviceMode;
use tauri::{AppHandle, Manager, Url, Webview};

pub use commands::{
    client_add_account, client_open_remote, client_remove_account, client_send_code, client_sign_in, client_sign_out,
    client_sso_cancel, client_sso_providers, client_sso_start, client_state, client_switch_account, client_take_open,
};
pub use lan::client_lan;
pub use release::client_release;
pub use mesh::{client_mesh, outbox_mesh};
pub use outbox::{
    draft_get, draft_list, draft_put, draft_remove, file_save, outbox_add, outbox_discard, outbox_kinds, outbox_list,
    outbox_retry, outbox_unsent,
};
pub use packages::{
    packages_addresses, packages_cancel, packages_delete, packages_download, packages_list, packages_status,
};
pub use sign_in_ask::{client_require_sign_in, client_sign_in_closed};
pub use sockets::{socket_close, socket_open, socket_send};
pub use speech::{speech_models, speech_speak, speech_speak_stop, speech_speak_stream, speech_transcribe};
pub use vault::{vault_call, vault_memory};

/// The scheme of the shell, and its origin (`http://<scheme>.localhost` on CEF and on Android's WebView).
pub const SHELL_SCHEME: &str = "moqui-shell";
pub const SHELL_ORIGIN: &str = moqui_client::SHELL_ORIGIN;
/// The scheme of the server's pages (the desktop's app windows, the mobile app's one webview on an app), and its origin.
pub const APP_SCHEME: &str = "moqui-app";
pub const APP_ORIGIN: &str = "http://moqui-app.localhost";

/// What the app does with its pages for the shell's commands: the desktop app has a main window and app windows, the
/// mobile app one webview that shows the shell or a server's app.
pub trait ShellHost: Send + Sync {
    /// Show the shell's page at `url` (on [`SHELL_ORIGIN`]), and the window or activity it is in.
    fn show_shell(&self, url: &Url);

    /// Close the server's pages of `account`, or of every account, with their sockets.
    fn close_remotes(&self, account: Option<&str>);

    /// Open `path` (`/qapps/...`, checked) of the current account's server as a page of the server.
    ///
    /// # Errors
    ///
    /// Returns why it did not open.
    fn open_remote(&self, path: &str) -> Result<(), String>;

    /// Whether the sign-in that the server page `page` asks for may show now ([`sign_in_ask`]): the desktop, whose main
    /// window shows it over the page's own, says no while the page's window is not the one in front or the shell is in
    /// a call.
    fn may_show_sign_in(&self, page: &str) -> bool {
        let _ = page;
        true
    }

    /// The person closed the sign-in that the server page `page` asked for: the shell again, and the page. On the
    /// desktop the page's window is still there; the mobile app opens the page at `path`, in the shell's place.
    fn back_to_page(&self, page: &str, path: &str) {
        let _ = (page, path);
        self.show_shell(&shell_url(None, None));
    }

    /// Open `url` in the system browser.
    fn open_external(&self, url: &Url);

    /// A name for this device in the user's device list.
    fn device_name(&self) -> String;

    /// The redirect URI of an SSO hand-back to this app (`moqui_client::sso::DESKTOP_REDIRECT`, or the one of a desktop
    /// app with an identifier of its own, or `MOBILE_REDIRECT`).
    fn sso_redirect(&self) -> &'static str;

    /// An SSO sign-in starts: the app makes sure the OS hands its redirect back to it.
    fn sso_starting(&self) {}

    /// Whether `webview` shows the shell now and may call the shell's commands. The desktop's capabilities grant them to
    /// the main window only, which shows only the shell; the mobile app's one webview shows a server's app too, so it
    /// checks the page and the `nonce` the command carries, the one the host handed the shell's current load
    /// (plans/archive/Mobile-Desktop.md "Remote applications and authentication").
    fn is_shell_page(&self, webview: &Webview, nonce: Option<&str>) -> bool {
        let _ = (webview, nonce);
        true
    }

    /// Whether the app can make requests: the mobile app's TLS verifier must be set up first, and a request without it
    /// would panic; the app's pages then answer from the store, and the commands that need the server refuse.
    fn network_ready(&self) -> bool {
        true
    }

    /// Whether the device has a secure lock screen (a PIN, pattern, password or biometric), where the app can tell: the
    /// phone does, and without one whoever holds it opens every account in the app, whose keys are not tied to the lock
    /// (plans/archive/Security-Review.md SEC-CLI-113). None on the desktop, whose sign-in is the computer's.
    fn device_secure(&self) -> Option<bool> {
        None
    }

    /// Whether the shell opens the build's start screen (`<client-conf start-path>`) as its home: the mobile app, whose
    /// one webview shows the server's page in place of the shell and whose Back leaves the app at it. The desktop, which
    /// opens a server's page in a window of its own, ignores the setting: its shell stays the home.
    fn opens_start_path(&self) -> bool {
        false
    }

    /// Ask the person, in the app's own native dialog, whether the vault's device memory may do `ask`: keep the open key
    /// on this device for a time, or open it from there (plans/archive/Vault-Instances.md V5). Its words are the app's
    /// own, never the page's, and it is the control: a server page's script can call `vault_memory` itself, so nothing
    /// the page sends counts as the person's consent. Waits for the answer, on a thread that may block (never the main
    /// thread), and at most about a minute, no answer being a no: a restore asks while it holds the account's memory
    /// lock, which the account's sign-out waits for. `account`: the account it is for, as the dialog names it
    /// ([`vault::account_text`], from the app's own record; empty when the app has none). The answer: yes, no, or busy
    /// when an earlier dialog is still open and nothing was shown; a host that cannot ask answers no, and device memory
    /// is refused there.
    fn confirm_vault_memory(&self, ask: vault::MemoryAsk, account: &str) -> vault::MemoryAnswer {
        let _ = (ask, account);
        vault::MemoryAnswer::No
    }

    /// An account signed in (a new key) and is the current one: the mobile app registers its push token with it.
    fn account_signed_in(&self, account: &str) {
        let _ = account;
    }

    /// An account's `key` is about to be revoked (a sign-out, a removal), on a thread that may block: the mobile app
    /// takes its push token back from the server first.
    fn account_signing_out(&self, account: &moqui_client::account::Account, key: &str) {
        let _ = (account, key);
    }

    /// An account is signed out here: its key is forgotten, whether its server heard (a sign-out with no network, a key
    /// the server no longer takes) or not. The mobile app takes its chat notifications and conversation shortcuts off
    /// the phone (plans/archive/Security-Review.md SEC-CLI-100), and what its push and calling state names of it, with no
    /// request to the server ([`Self::account_signing_out`] has that part, when the server can be reached).
    fn account_signed_out(&self, account: &str) {
        let _ = account;
    }

    /// The current account is changing or signing out. The mobile app blocks the shared server-page origin
    /// until its storage has been cleared (SEC-CLI-81). Desktop windows have separate browser profiles.
    fn clear_page_storage(&self) {}

    /// An account's data on this device is deleted (a shared device's sign-out, a sign-out that forgets, a removal):
    /// the desktop clears its shell window's HTTP cache, where the server's answers the shell showed may be kept
    /// (its app windows' caches are in the account's own browser profile, deleted at the next start).
    fn clear_http_cache(&self) {}

    /// Start the download of `revision` of an account's offline map package, queued already
    /// (plans/archive/Maps-Offline.md §2.4): by default a task of the host, a thread ([`packages::run_task`], the desktop's);
    /// the mobile app hands it to its `PackageDownloadWorker` (WorkManager), on an unmetered network with `wifi_only`.
    ///
    /// # Errors
    ///
    /// Returns why it did not start.
    fn start_package_download(
        &self,
        core: &Arc<Client>,
        host: &Arc<dyn ClientHost>,
        account: &str,
        package_id: &str,
        revision: i64,
        wifi_only: bool,
    ) -> Result<(), String> {
        let _ = wifi_only;
        packages::run_task(core, host, account, package_id, revision)
    }

    /// A package's download was cancelled or the package deleted: the mobile app cancels its worker too.
    fn cancel_package_download(&self, account: &str, package_id: &str) {
        let _ = (account, package_id);
    }

    /// An account's packages are forgotten (its data deleted): the mobile app cancels its workers of them.
    fn cancel_package_downloads(&self, account: &str) {
        let _ = account;
    }
}

/// The shell's own files, as the scheme serves them: from disk ([`Assets`], the desktop) or from the app's embedded
/// assets (the mobile app).
pub trait ShellFiles: Send + Sync {
    /// Whether `path` is one of the shell's own (answered from its files or not found, never forwarded).
    fn is_static(&self, path: &str) -> bool;

    /// The file of `path`, or none.
    fn read(&self, path: &str) -> Option<Asset>;
}

impl ShellFiles for Assets {
    fn is_static(&self, path: &str) -> bool {
        Assets::is_static(self, path)
    }

    fn read(&self, path: &str) -> Option<Asset> {
        Assets::read(self, path)
    }
}

/// The client's state on the app, managed while it runs as a client of a server.
pub struct ClientState {
    pub core: Arc<Client>,
    /// The app as the core's host.
    pub host: Arc<dyn ClientHost>,
    /// What the app does with its pages.
    pub shell: Arc<dyn ShellHost>,
    pub files: Box<dyn ShellFiles>,
    /// What the shell tells the user when it next loads an account (a sign-in that kept the account personal).
    notice: Mutex<HashMap<String, String>>,
    /// Accounts whose data the pages keep (scoped browser storage, the crypto store) is to be cleared: by the shell when
    /// it next loads, and by the next page of the server.
    cleared: Mutex<Cleared>,
    /// A check that the current account's key still signs in is under way.
    pub checking: AtomicBool,
    /// An SSO sign-in waiting for the browser to come back, with the device mode chosen for it.
    sso: Mutex<Option<(moqui_client::sso::Pending, Option<DeviceMode>)>>,
    /// A comms screen to show in the shell (a link of the OS or a notification), until the shell of a signed-in account
    /// takes it (`client_take_open`), so one opened while the shell signs in or loads is shown after. A sign-in keeps
    /// it only for the account that was current when it came, signed out: another account's sign-in drops it.
    open_pending: Mutex<Option<String>>,
    /// A page's ask for its account's sign-in, which the shell shows ([`sign_in_ask`]).
    sign_in_ask: Mutex<sign_in_ask::SignInAsk>,
    /// The token of the shell's last load by the host with a query ([`Self::load_shell`]), which the shell's
    /// `client_state` answers once: the shell takes its query (signIn, failed, server) only from such a load.
    load_token: Mutex<Option<String>>,
    /// Which pages (by webview label) may call the vault, each with its top-level document's path: those whose document
    /// is a vault screen's and that loaded no other screen or frame since but that document's own ([`vault::note_request`]);
    /// `None` for a page that may not.
    vault_pages: Mutex<HashMap<String, Option<String>>>,
    /// The app's dialog of the vault's device memory ([`ShellHost::confirm_vault_memory`]): one at a time, and none
    /// for a while after the person declines.
    pub vault_asking: Arc<vault::MemoryAsking>,
}

impl ClientState {
    pub fn new(
        core: Arc<Client>,
        host: Arc<dyn ClientHost>,
        shell: Arc<dyn ShellHost>,
        files: Box<dyn ShellFiles>,
    ) -> Self {
        Self {
            core,
            host,
            shell,
            files,
            notice: Mutex::new(HashMap::new()),
            cleared: Mutex::new(Cleared::default()),
            checking: AtomicBool::new(false),
            sso: Mutex::new(None),
            open_pending: Mutex::new(None),
            sign_in_ask: Mutex::default(),
            load_token: Mutex::new(None),
            vault_pages: Mutex::new(HashMap::new()),
            vault_asking: Arc::new(vault::MemoryAsking::default()),
        }
    }

    /// Keep `path` for the shell of a signed-in account to show when it takes it (`client_take_open`). While the current
    /// account is signed in it goes before a sign-in that a page asked for, which ends: the shell that loads, or is poked,
    /// shows the account and takes the path. Signed out, the sign-in goes on and the path is shown after it.
    pub fn keep_open(&self, path: String) {
        *moqui_lib::sync::lock(&self.open_pending) = Some(path);
        if self.core.current().is_some_and(|(_, key)| key.is_some()) {
            self.give_up_sign_in_ask();
        }
    }

    /// Whether a path waits for the shell of the current account, which is signed in ([`Self::keep_open`]).
    fn open_waits(&self) -> bool {
        moqui_lib::sync::lock(&self.open_pending).is_some() && self.core.current().is_some_and(|(_, key)| key.is_some())
    }

    /// The accounts whose data a page of the server is to clear, told once.
    pub fn take_cleared_for_app(&self) -> Vec<String> {
        std::mem::take(&mut moqui_lib::sync::lock(&self.cleared).app)
    }

    /// The account and key of the account a page shows ([`ClientHost::page_account`]).
    pub fn account_of(&self, page: &str) -> Option<(Account, Option<String>)> {
        self.core.account_of(self.host.as_ref(), page)
    }

    /// Load the shell again (another account, signed out), with `query` (`signIn=1` for the sign-in).
    pub fn load_shell(&self, query: Option<&str>) {
        // a query comes with a token the shell's state answers once, so only the host's load sets what the shell does
        let token = query.and_then(|_| moqui_client::store::new_client_ref().ok());
        moqui_lib::sync::lock(&self.load_token).clone_from(&token);
        self.shell.show_shell(&shell_url(query, token.as_deref()));
    }
}

/// The client's state on `app`, or why there is none.
///
/// # Errors
///
/// Returns an error when the app does not run as a client of a server.
pub fn state(app: &AppHandle) -> Result<tauri::State<'_, ClientState>, String> {
    app.try_state::<ClientState>()
        .ok_or_else(|| "Not a client of a server".to_string())
}

/// The shell's page, with `query` and the token that says the host loaded it.
pub fn shell_url(query: Option<&str>, token: Option<&str>) -> Url {
    let text = match (query, token) {
        (Some(query), Some(token)) => format!("{SHELL_ORIGIN}/?{query}&load={token}"),
        (Some(query), None) => format!("{SHELL_ORIGIN}/?{query}"),
        _ => format!("{SHELL_ORIGIN}/"),
    };
    Url::parse(&text).unwrap_or_else(|_| unreachable!("the shell's url parses"))
}

/// The storage scopes (account ids) whose page data each origin is to clear; each list is taken once.
#[derive(Default)]
pub struct Cleared {
    pub shell: Vec<String>,
    pub app: Vec<String>,
}

impl Cleared {
    pub fn add(&mut self, id: &str) {
        for list in [&mut self.shell, &mut self.app] {
            if !list.iter().any(|kept| kept == id) {
                list.push(id.to_string());
            }
        }
    }
}

#[cfg(test)]
#[path = "lib_tests.rs"]
mod tests;
