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

//! The client's state while the app runs as a client of a server, for any host (plans/archive/Mobile-Desktop.md §4
//! configuration 3, MD3 and MD4): the accounts and their keys, their stores, the conf, the mirror, the outbox's sender,
//! the proxy and the pages' sockets. The host (the desktop app on Tauri, later the mobile app) holds a [`Client`] in an
//! `Arc` and gives it a [`ClientHost`] for what only it can do: know which account a page shows, tell its pages, and
//! check a key the server refused.
//!
//! The threads it starts (the outbox's sender, the mirror, the key renewal) are plain threads with blocking requests,
//! as the rest of this crate. They hold the `Client` until [`Client::shutdown`] ends them; the pages' sockets hold it
//! weakly, so a host that makes a new `Client` (the mobile app's activity made again) shuts the old one down and it
//! goes, with its stores.

use std::collections::HashMap;
use std::path::Path;
use std::sync::{Arc, Condvar, Mutex, OnceLock};
use std::time::Duration;

use serde_json::Value;

use crate::account::{Account, Accounts};
use crate::bridge::Sockets;
use crate::conf::{ClientConf, DeviceMode};
use crate::keys::Keys;
use crate::lan::{Path as Reached, Routes};
use crate::packages::Packages;
use crate::proxy::Proxy;
use crate::store::Store;
use crate::stores::Stores;
use crate::sync::feeds::Feeds;
use crate::sync::flush::Flusher;
use crate::sync::mirror::Mirror;
use crate::vault::Vaults;
use crate::{modes, offline};

/// What the client asks of its host, whose pages (webviews, by label) these are.
pub trait ClientHost: Send + Sync {
    /// The id of the account the page `page` shows: the shell's is the current one, an app window's its own. None for
    /// a page that shows none.
    fn page_account(&self, page: &str) -> Option<String>;

    /// Whether `page` is the shell, whose `/notws` opening starts the mirror.
    fn is_shell(&self, page: &str) -> bool;

    /// Tell the account's pages of an outbox change: `event` (`{kind}`) to their `window.__moquiOutboxEvent`.
    fn notify_pages(&self, account: &str, event: &Value);

    /// An event of a socket a page holds ([`crate::bridge::event_json`]) to its `window.__moquiSocketEvent(id, event)`.
    fn socket_event(&self, page: &str, id: u64, event: &Value);

    /// The server answered 401 to a request with the account's key: check that the key still signs in, and if it does
    /// not, sign the account out here.
    fn check_key(&self, account: &Account);
}

/// The client's settings, read the first time they are asked for, and how the host reads them.
struct Settings {
    conf: OnceLock<ClientConf>,
    read: Box<dyn Fn() -> ClientConf + Send + Sync>,
}

impl Settings {
    fn get(&self) -> &ClientConf {
        self.conf.get_or_init(|| (self.read)())
    }
}

/// The client's state, shared by the host and the client's threads.
pub struct Client {
    /// Shared with the proxy's paths, which remember the local addresses that answered ([`crate::lan`]).
    pub(crate) accounts: Arc<Mutex<Accounts>>,
    pub(crate) keys: Keys,
    /// The accounts' stores, in `data/` of the client's directory.
    pub(crate) stores: Stores,
    /// The accounts' offline map packages, beside their stores (plans/archive/Maps-Offline.md §2.4).
    packages: Packages,
    /// The client's settings, which each connection asks for the build's key pin too ([`crate::pins`]).
    conf: Arc<Settings>,
    /// Each account's comms apps ([`comms_roots_in`]), once known: the one its screens are under first, never empty.
    comms: Mutex<HashMap<String, Vec<String>>>,
    /// When each account's server that takes no app this old was last asked again, ms since the epoch ([`Self::waits_for_update`]).
    asked_again: Mutex<HashMap<String, i64>>,
    pub(crate) mirror: Mirror,
    /// The changes feeds' runs (MD5).
    pub(crate) feeds: Feeds,
    /// Wakes the thread that sends the outboxes.
    pub(crate) flusher: Flusher,
    pub(crate) proxy: Proxy,
    pub(crate) sockets: Sockets,
    /// The accounts' vault sessions and what the app keeps of their vaults (`vault/`).
    vault: Vaults,
    /// The accounts' own mesh radios (plans/archive/Chat-Mesh.md §4.7), with the `mesh` feature.
    pub(crate) mesh: crate::mesh::Radios,
    /// Set by [`Self::shutdown`], which the threads wait on.
    stopped: Mutex<bool>,
    stop: Condvar,
}

impl Client {
    /// The client of the directory `dir` (`accounts.json`, `data/`), with its keys in `keys` and its settings read by
    /// `read_conf` the first time they are asked for.
    ///
    /// # Errors
    ///
    /// Returns an error when the proxy's HTTP client cannot be made.
    pub fn new(dir: &Path, keys: Keys, read_conf: Box<dyn Fn() -> ClientConf + Send + Sync>) -> Result<Self, String> {
        let accounts = Arc::new(Mutex::new(Accounts::load(dir)));
        let routes = Arc::new(Routes::new(Some(Arc::clone(&accounts))));
        let conf = Arc::new(Settings {
            conf: OnceLock::new(),
            read: read_conf,
        });
        let pinned = Arc::clone(&conf);
        crate::pins::set_source(Box::new(move || pinned.get().pins.clone()));
        Ok(Self {
            accounts,
            keys,
            stores: Stores::new(dir),
            packages: Packages::new(dir),
            conf,
            comms: Mutex::new(HashMap::new()),
            asked_again: Mutex::default(),
            mirror: Mirror::default(),
            feeds: Feeds::default(),
            flusher: Flusher::default(),
            proxy: Proxy::with_routes(routes).map_err(|err| err.to_string())?,
            sockets: Sockets::default(),
            vault: Vaults::new(dir),
            mesh: crate::mesh::Radios::default(),
            stopped: Mutex::new(false),
            stop: Condvar::new(),
        })
    }

    /// The accounts signed in here, and the current one.
    pub fn accounts(&self) -> &Mutex<Accounts> {
        &self.accounts
    }

    /// The device keys.
    pub fn keys(&self) -> &Keys {
        &self.keys
    }

    /// The accounts' stores.
    pub fn stores(&self) -> &Stores {
        &self.stores
    }

    /// The accounts' offline map packages.
    pub fn packages(&self) -> &Packages {
        &self.packages
    }

    /// Download `revision` of an account's map package and install it (plans/archive/Maps-Offline.md §2.4), on this thread,
    /// within the conf's `packages-max-mb`; a 401 has `host` check the key; `runner` names who runs it (Android's work
    /// id, whose stop pauses this run only). The state it ended in.
    pub fn download_package(
        &self,
        host: Option<&dyn ClientHost>,
        account: &str,
        package_id: &str,
        revision: i64,
        runner: Option<&str>,
    ) -> crate::packages::Status {
        let Some(server) = crate::packages::ProxyServer::of(self, account, host) else {
            return crate::packages::Status::failed(revision, "NOT_FOUND", "The account is not on this device", false);
        };
        crate::packages::download_by(
            &self.packages,
            &server,
            account,
            package_id,
            revision,
            self.conf().packages_max_bytes(),
            runner,
        )
    }

    /// The account's map packages as its server lists them now.
    ///
    /// # Errors
    ///
    /// Returns why the list was not read.
    pub fn list_packages(
        &self,
        host: Option<&dyn ClientHost>,
        account: &str,
    ) -> Result<Vec<crate::packages::PackageEntry>, String> {
        let server =
            crate::packages::ProxyServer::of(self, account, host).ok_or("The account is not on this device")?;
        crate::packages::list(&server).map_err(|(_, reason)| reason)
    }

    /// The mirror runs.
    pub fn mirror(&self) -> &Mirror {
        &self.mirror
    }

    /// The wake of the thread that sends the outboxes.
    pub fn flusher(&self) -> &Flusher {
        &self.flusher
    }

    /// The pages' requests forwarded to the servers.
    pub fn proxy(&self) -> &Proxy {
        &self.proxy
    }

    /// The accounts' vault sessions, rollback memory and device memory.
    pub fn vault(&self) -> &Vaults {
        &self.vault
    }

    /// The pages' sockets.
    pub fn sockets(&self) -> &Sockets {
        &self.sockets
    }

    /// Stop the client: its threads end (the outbox's sender and the key renewal at once, a mirror run at its next
    /// request), no mirror or socket starts again, and the pages' sockets close. The stores close once the last holder
    /// of the `Client` lets it go.
    pub fn shutdown(&self) {
        *moqui_lib::sync::lock(&self.stopped) = true;
        self.stop.notify_all();
        self.flusher.wake();
        self.mirror.cancel();
        self.sockets.close_all();
        self.mesh.stop_all();
    }

    /// Whether [`Self::shutdown`] was called.
    pub fn is_stopped(&self) -> bool {
        *moqui_lib::sync::lock(&self.stopped)
    }

    /// Wait for `timeout`, or until the client is shut down; whether it is.
    pub(crate) fn wait_stopped(&self, timeout: Duration) -> bool {
        let guard = moqui_lib::sync::lock(&self.stopped);
        let (stopped, _) = moqui_lib::sync::wait_timeout_while(&self.stop, guard, timeout, |stopped| !*stopped);
        *stopped
    }

    /// The current account and its key, if it has one.
    pub fn current(&self) -> Option<(Account, Option<String>)> {
        let account = moqui_lib::sync::lock(&self.accounts).current().cloned()?;
        let key = self.keys.get(&account.id);
        Some((account, key))
    }

    /// The account and key of an account id.
    pub fn account(&self, id: &str) -> Option<(Account, Option<String>)> {
        let account = moqui_lib::sync::lock(&self.accounts).get(id).cloned()?;
        let key = self.keys.get(&account.id);
        Some((account, key))
    }

    /// The account and key of the account a page shows ([`ClientHost::page_account`]).
    pub fn account_of(&self, host: &dyn ClientHost, page: &str) -> Option<(Account, Option<String>)> {
        self.account(&host.page_account(page)?)
    }

    /// The client's settings, read the first time they are asked for.
    pub fn conf(&self) -> &ClientConf {
        self.conf.get()
    }

    /// Run `work` on the store of the account `id`, opened if it is not yet; none for an account no longer kept here
    /// (so a late answer does not make the store of a forgotten account again), or a store that does not open.
    pub fn with_store<T>(&self, id: &str, work: impl FnOnce(&Store) -> T) -> Option<T> {
        // asked under the stores' lock, so an account removed before its store is forgotten is never opened again
        let kept = || moqui_lib::sync::lock(&self.accounts).get(id).is_some();
        self.stores.with(id, self.conf().store_max_bytes(), kept, work)
    }

    /// The device mode an account's data is kept by ([`modes::effective`]).
    pub fn mode_of(&self, id: &str) -> DeviceMode {
        let mode = moqui_lib::sync::lock(&self.accounts)
            .get(id)
            .and_then(|account| account.device_mode);
        modes::effective(mode, self.conf().device_mode)
    }

    /// The comms app of an account's server: `calls.appRoot` of its kept client config, else the default.
    pub fn comms_root_of(&self, id: &str) -> String {
        self.comms_roots_of(id).swap_remove(0)
    }

    /// Every comms app the account may open, [`Self::comms_root_of`] first: a link under any of them is a link to a comms screen.
    pub fn comms_roots_of(&self, id: &str) -> Vec<String> {
        if let Some(roots) = moqui_lib::sync::lock(&self.comms).get(id) {
            return roots.clone();
        }
        let kept = self
            .with_store(id, |store| store.answer("/qapps/clientConfig", ""))
            .flatten();
        let roots = comms_roots_in(kept.as_ref().map_or(&[], |config| &config.body));
        moqui_lib::sync::lock(&self.comms).insert(id.to_string(), roots.clone());
        roots
    }

    /// What the account's server supports of the client's sync (its `clientApi` and features), from its kept client
    /// config; MD4's when none is kept.
    pub fn server_sync_of(&self, id: &str) -> crate::login::ServerSync {
        crate::sync::feeds::server_of(self, id)
    }

    /// The oldest version the account's server takes, when this app is older ([`crate::outdated`]): by its last answer, else
    /// by its kept client config. The account's data stays as it is, its outbox and drafts included.
    pub fn outdated(&self, id: &str) -> Option<String> {
        let server = moqui_lib::sync::lock(&self.accounts).get(id)?.server.clone();
        self.proxy
            .refused_as_older(&server)
            .or_else(|| self.server_sync_of(id).outdated)
    }

    /// [`Self::outdated`] for what the app does by itself, which then sends and reads nothing. A server may take this version
    /// again, and only the open app asks for its client config: one kept for an hour is asked for here first, once an hour.
    pub(crate) fn waits_for_update(&self, account: &Account, key: &str) -> bool {
        self.waits_for_update_at(account, key, crate::store::now_ms())
    }

    pub(crate) fn waits_for_update_at(&self, account: &Account, key: &str, now: i64) -> bool {
        const AGAIN_MS: i64 = 60 * 60 * 1000;
        const PATH: &str = "/qapps/clientConfig";
        let id = &account.id;
        if self.outdated(id).is_none() {
            return false;
        }
        let is_old = |at: i64| now.saturating_sub(at) >= AGAIN_MS;
        let kept_ms = self
            .with_store(id, |store| store.answer(PATH, ""))
            .flatten()
            .map_or(0, |kept| kept.stored_ms);
        {
            let mut asked = moqui_lib::sync::lock(&self.asked_again);
            if !is_old(kept_ms) || !asked.get(id).is_none_or(|at| is_old(*at)) {
                return true;
            }
            asked.insert(id.clone(), now);
        }
        let request = crate::proxy::Request {
            method: "GET".to_string(),
            path: PATH.to_string(),
            headers: vec![("Accept".to_string(), "application/json".to_string())],
            body: Vec::new(),
        };
        // a refusal is noted by the proxy; a 401 is for the next request that needs the key
        let answer = self.proxy.send_within(
            &account.server,
            Some(key),
            crate::SHELL_ORIGIN,
            request,
            Some(Duration::from_secs(20)),
        );
        let config = answer
            .ok()
            .filter(|upstream| upstream.status == 200)
            .and_then(|upstream| upstream.body().ok())
            .filter(|body| serde_json::from_slice::<Value>(body).is_ok_and(|config| config["server"].is_object()));
        if let Some(config) = config {
            self.with_store(id, |store| {
                offline::keep(store, offline::Kind::Shell, PATH, "", &config)
            });
        }
        self.outdated(id).is_some()
    }

    /// Whether the account's server was refused at its last request because its key is not one this app was built for
    /// ([`crate::pins`]).
    pub fn wrong_key(&self, id: &str) -> bool {
        let server = moqui_lib::sync::lock(&self.accounts)
            .get(id)
            .map(|account| account.server.clone());
        server.is_some_and(|server| self.proxy.wrong_key(&server))
    }

    /// The comms app of an account as noted in memory, never read from the store or the conf (for the main thread).
    pub fn noted_comms_root(&self, id: &str) -> Option<String> {
        moqui_lib::sync::lock(&self.comms).get(id)?.first().cloned()
    }

    /// Forget the noted comms app of an account (it was removed).
    pub fn forget_comms_root(&self, id: &str) {
        moqui_lib::sync::lock(&self.comms).remove(id);
    }

    /// A client config of an account was answered by its server: its comms apps noted, and the pin and local addresses
    /// of its LAN path kept (`server.features.lan`, [`Routes::learn`]); a pin only from an answer over the public name
    /// (`over_lan` false: the sign-in's, or a page's request whose answer did not come on a local address).
    pub fn config_seen(&self, id: &str, body: &[u8], over_lan: bool) {
        moqui_lib::sync::lock(&self.comms).insert(id.to_string(), comms_roots_in(body));
        let server = moqui_lib::sync::lock(&self.accounts)
            .get(id)
            .map(|account| account.server.clone());
        let config: Option<Value> = serde_json::from_slice(body).ok();
        if let Some(config) = &config {
            // the server's radios, the user's addresses and follows, the direct rooms' people
            // (plans/archive/Chat-Mesh.md §4.7)
            crate::mesh::config_seen(self, id, &config["server"]["features"]["mesh"]);
        }
        if let (Some(server), Some(config)) = (server, config) {
            self.proxy
                .routes()
                .learn(&server, &config["server"]["features"]["lan"], over_lan);
        }
    }

    /// The server of the account `id` said its local addresses over the mesh ([`Routes::heard_by_mesh`]): whether they
    /// were taken.
    #[cfg_attr(not(feature = "mesh"), allow(dead_code))]
    pub(crate) fn addresses_heard(&self, id: &str, addresses: &[String]) -> bool {
        let server = moqui_lib::sync::lock(&self.accounts)
            .get(id)
            .map(|account| account.server.clone());
        server.is_some_and(|server| self.proxy.routes().heard_by_mesh(&server, addresses))
    }

    /// The path the server of the account `id` was last reached on: its name, a local address, or neither.
    pub fn path_of(&self, id: &str) -> Reached {
        let server = moqui_lib::sync::lock(&self.accounts)
            .get(id)
            .map(|account| account.server.clone());
        server.map_or(Reached::Internet, |server| self.proxy.routes().path(&server))
    }

    /// Set the local addresses the user entered for the account `id`, for a routed network with no multicast, and
    /// save the accounts.
    ///
    /// # Errors
    ///
    /// Returns an error for an account not here, or when the accounts cannot be saved.
    pub fn set_local_addresses(&self, id: &str, addresses: &[String]) -> Result<(), String> {
        let server = {
            let mut accounts = moqui_lib::sync::lock(&self.accounts);
            if !accounts.set_local_addresses(id, addresses) {
                return Err("The account is not on this device".to_string());
            }
            accounts.save().map_err(|err| err.to_string())?;
            accounts
                .get(id)
                .map(|account| account.server.clone())
                .unwrap_or_default()
        };
        self.proxy.routes().addresses_changed(&server);
        Ok(())
    }

    /// The local addresses of the account `id` ([`crate::lan::addresses_of`]); none for an account not here.
    pub fn local_addresses(&self, id: &str) -> Option<Value> {
        moqui_lib::sync::lock(&self.accounts)
            .get(id)
            .map(crate::lan::addresses_of)
    }

    /// Read the conf and the current account's comms app on a thread of their own, so neither is first read on the
    /// host's main thread (a deep link) or holds up the shell's first request.
    pub fn warm(self: &Arc<Self>) {
        let client = Arc::clone(self);
        let started = std::thread::Builder::new()
            .name("client-warm".to_string())
            .spawn(move || {
                client.conf();
                let current = moqui_lib::sync::lock(&client.accounts)
                    .current()
                    .map(|account| account.id.clone());
                if let Some(id) = current {
                    client.comms_root_of(&id);
                }
            });
        if let Err(err) = started {
            tracing::warn!("The client's conf was not read ahead: {err}");
        }
    }
}

/// The comms apps of a client config's JSON: `calls.appRoot`, the default where it has none, then the others of `calls.appRoots`.
fn comms_roots_in(config: &[u8]) -> Vec<String> {
    let config: Value = serde_json::from_slice(config).unwrap_or_default();
    let calls = &config["calls"];
    let own = calls["appRoot"]
        .as_str()
        .filter(|root| !root.is_empty())
        .unwrap_or(offline::DEFAULT_COMMS_ROOT);
    let mut roots = vec![own.to_string()];
    for root in calls["appRoots"].as_array().into_iter().flatten() {
        if let Some(path) = root["path"].as_str().filter(|path| !path.is_empty() && *path != own) {
            roots.push(path.to_string());
        }
    }
    roots
}

#[cfg(test)]
#[path = "app_tests.rs"]
mod tests;
