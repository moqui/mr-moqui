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

//! Reaching an account's server on the LAN when its public name cannot be reached (plans/archive/Chat-Mesh.md §4.8):
//! the provider down and the local network up, or a site's routed network with no internet at all.
//!
//! An account learns the pins of its server's keys and the server's local addresses from the client config, over the
//! public name, which WebPKI checks ([`Routes::learn`]); one with no pin never leaves the public name. The server lists
//! the pins that are good now and the account keeps exactly those: the nodes behind one name may each have a key of
//! their own, and a local address may present any of them, while a key that was replaced is no longer taken. A pin the
//! server did not name for thirty days ends by itself ([`Account::good_pins`]). A request (the proxy's,
//! [`crate::proxy`]) or a socket ([`crate::socket`]) goes to the configured address first. When that fails to connect (no answer, a name that does not resolve, a TLS failure: not
//! an HTTP error) the local addresses are scanned: those that answered before, those the user entered and those the
//! server announced, probed a quarter second apart so the earlier ones win, then the first eight a short DNS-SD browse
//! for `_moqui._tcp` finds ([`discover`]). A probe connects by IP with the ALPN `moqui-lan/1` and checks the key
//! against the pins ([`moqui_lib::lan::client_config`]); a key that does not match is refused like an unreachable
//! address and never remembered. One scan runs for a server at a time: the requests that fail meanwhile wait for its
//! result. The request then goes to the address found with the server's configured name in its `Host` header. What
//! answered is used from then on and remembered in `accounts.json`; while on a local address the public name is
//! checked every minute on a thread of its own, by a TLS handshake checked by WebPKI (a captive portal does not pass),
//! and the next request goes back to it once it does. After no path answered, the local addresses wait 15 seconds
//! from that failure before they are scanned again. [`Routes::path`] says which path an account's server is on, for
//! the shell's status.

use std::collections::HashMap;
use std::net::{IpAddr, SocketAddr, TcpStream, ToSocketAddrs};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{mpsc, Arc, Condvar, Mutex, OnceLock};
use std::time::{Duration, Instant};

use moqui_lib::error::Error;
use moqui_lib::sync::lock;
use moqui_lib::tls_pin::{hex, parse_hex};

use crate::account::{Account, Accounts};

/// Seconds to connect to a local address: a LAN answers at once, and each one tried holds up the request.
pub(crate) const LAN_CONNECT: Duration = Duration::from_secs(3);

/// How long a DNS-SD browse waits for answers.
const BROWSE: Duration = Duration::from_millis(1500);

/// How often the public name is checked while the server is reached on a local address.
const CHECK_EVERY: Duration = Duration::from_secs(60);

/// How long the local addresses are not scanned again after none answered: a server down everywhere is not asked on
/// every address for every request.
const RETRY_AFTER: Duration = Duration::from_secs(15);

/// The local addresses an account remembers.
const REMEMBERED: usize = 4;

/// The most pins an account keeps.
pub(crate) const PINS: usize = 32;

/// How old a pin's date may be before it is written again, so not every client config writes the accounts.
const DATED_EVERY: u64 = 24 * 60 * 60;

/// How far a server's clock moves against this device's before it is kept again.
const CLOCK_MOVED_MS: u64 = 60_000;

/// The most listed addresses one scan looks up and probes, and the most DNS-SD answers it takes.
const LISTED: usize = 16;
const DISCOVERED: usize = 8;

/// The wait between one probe's start and the next's in a scan: the earlier addresses win when several answer.
const STAGGER: Duration = Duration::from_millis(250);

/// The longest a whole TLS handshake of a probe or the check of the public name may take, however slowly a host on the
/// LAN answers each read.
const HANDSHAKE_LIMIT: Duration = Duration::from_secs(5);

/// The longest a request waits for another's scan of the same server: the longest a scan takes (the listed addresses'
/// race, the browse, the discovered addresses' race, each race its stagger and a whole handshake), and ten seconds more.
const SCAN_WAIT: Duration = STAGGER
    .saturating_mul((LISTED + DISCOVERED) as u32)
    .saturating_add(HANDSHAKE_LIMIT.saturating_mul(2))
    .saturating_add(BROWSE)
    .saturating_add(Duration::from_secs(10));

/// Which path an account's server is reached on.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum Path {
    /// Its configured address (the public name), or not tried yet.
    #[default]
    Internet,
    /// A local address, with its pinned key.
    Lan,
    /// Neither answered at the last try.
    Offline,
}

impl Path {
    /// `internet`, `lan` or `offline`.
    #[must_use]
    pub fn as_str(self) -> &'static str {
        match self {
            Self::Internet => "internet",
            Self::Lan => "lan",
            Self::Offline => "offline",
        }
    }
}

/// Where one try goes.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Target {
    /// The configured address, checked by WebPKI.
    Internet,
    /// A local address, whose key must be one of `pins`.
    Lan { address: SocketAddr, pins: Arc<[[u8; 32]]> },
}

/// How one try failed.
#[derive(Debug)]
pub enum Tried<E> {
    /// Nothing answered there (no connection, no name, a TLS failure or another key): the next path is tried.
    Unreachable(String),
    /// The server answered, or failed after the connection was made: no other path is tried.
    Answered(E),
}

/// An account's LAN settings, as the paths read them.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub(crate) struct LanConf {
    pub pins: Vec<[u8; 32]>,
    pub remembered: Vec<String>,
    pub entered: Vec<String>,
    pub announced: Vec<String>,
    /// Said by the server's radio: only addresses in the private ranges are tried.
    pub heard: Vec<String>,
}

/// What is known of one server's paths.
#[derive(Default)]
struct State {
    /// The local address in use, while the public name does not answer.
    lan: Option<SocketAddr>,
    path: Path,
    /// When the public name was last checked, or the local address taken.
    checked: Option<Instant>,
    /// When the last scan found no path.
    failed: Option<Instant>,
    /// The check found the public name answering: the next try goes there first.
    public_back: Arc<AtomicBool>,
    /// A check of the public name is running: no other starts until it ends.
    checking: Arc<AtomicBool>,
}

/// The end of a check of the public name: the next may start.
struct CheckDone(Arc<AtomicBool>);

impl Drop for CheckDone {
    fn drop(&mut self) {
        self.0.store(false, Ordering::Relaxed);
    }
}

/// One scan of a server's local addresses, which the requests that come while it runs wait for.
#[derive(Default)]
struct Scan {
    found: Mutex<Option<Option<SocketAddr>>>,
    ready: Condvar,
}

/// The end of a scan, however it ends (a panic in a probe or the discovery included): a result stored (none, when the
/// scan stored none), its waiters woken, and the scan let go so the next failing request starts another.
struct ScanGuard<'a> {
    routes: &'a Routes,
    base: &'a str,
    scan: &'a Arc<Scan>,
}

impl Drop for ScanGuard<'_> {
    fn drop(&mut self) {
        {
            let mut found = lock(&self.scan.found);
            if found.is_none() {
                *found = Some(None);
            }
        }
        self.scan.ready.notify_all();
        let mut scans = lock(&self.routes.scans);
        if scans.get(self.base).is_some_and(|kept| Arc::ptr_eq(kept, self.scan)) {
            scans.remove(self.base);
        }
    }
}

/// The local addresses DNS-SD finds for any of the pins.
pub type Discover = Box<dyn Fn(&[[u8; 32]]) -> Vec<SocketAddr> + Send + Sync>;

/// Whether a local address answers with one of the pinned keys.
pub type Probe = Arc<dyn Fn(SocketAddr, &[[u8; 32]]) -> bool + Send + Sync>;

/// A local address client's pins and timeout.
type ClientKey = (Vec<[u8; 32]>, Duration);

/// The paths to the accounts' servers, and the clients of their local addresses.
pub struct Routes {
    accounts: Option<Arc<Mutex<Accounts>>>,
    state: Mutex<HashMap<String, State>>,
    scans: Mutex<HashMap<String, Arc<Scan>>>,
    clients: Mutex<HashMap<ClientKey, reqwest::blocking::Client>>,
    discover: Discover,
    probe: Probe,
    retry_after: Duration,
}

impl Routes {
    /// The paths of the servers of `accounts` (none: the public names only), found on the LAN by DNS-SD.
    #[must_use]
    pub fn new(accounts: Option<Arc<Mutex<Accounts>>>) -> Self {
        Self::with_discovery(accounts, Box::new(|pins| discover(pins, BROWSE)))
    }

    /// [`Self::new`] with another discovery (a test's).
    #[must_use]
    pub fn with_discovery(accounts: Option<Arc<Mutex<Accounts>>>, discover: Discover) -> Self {
        Self::with_parts(accounts, discover, Arc::new(probe))
    }

    /// [`Self::with_discovery`] with another probe of a local address (a test's).
    #[must_use]
    pub fn with_parts(accounts: Option<Arc<Mutex<Accounts>>>, discover: Discover, probe: Probe) -> Self {
        Self {
            accounts,
            state: Mutex::new(HashMap::new()),
            scans: Mutex::new(HashMap::new()),
            clients: Mutex::new(HashMap::new()),
            discover,
            probe,
            retry_after: RETRY_AFTER,
        }
    }

    /// These paths with another wait after a scan found nothing (a test's).
    #[must_use]
    pub fn retrying_after(mut self, wait: Duration) -> Self {
        self.retry_after = wait;
        self
    }

    /// The path the server `base` was last reached on.
    #[must_use]
    pub fn path(&self, base: &str) -> Path {
        lock(&self.state).get(base).map(|state| state.path).unwrap_or_default()
    }

    /// The LAN settings of the server `base`: those of its first account with a good pin. None without one, or for a
    /// server not on https.
    pub(crate) fn conf(&self, base: &str) -> Option<LanConf> {
        if !base.starts_with("https://") {
            return None;
        }
        let now = now_secs();
        let accounts = lock(self.accounts.as_ref()?);
        let (account, pins) = accounts
            .list()
            .iter()
            .filter(|account| account.server == base)
            .map(|account| (account, account.good_pins(now)))
            .find(|(_, pins)| !pins.is_empty())?;
        Some(LanConf {
            pins,
            remembered: account.remembered_local.clone(),
            entered: account.local_addresses.clone(),
            announced: account.server_local.clone(),
            heard: account.mesh_local.clone(),
        })
    }

    /// Run `attempt` on the paths of `base` in turn until one is reached: the configured address (or the local one in
    /// use), then the local address a scan finds ([`candidates`], then DNS-SD). A local address that answered is kept
    /// and remembered; an answer of the server's ([`Tried::Answered`]) ends it.
    ///
    /// # Errors
    ///
    /// Returns the configured address's failure when no path was reached, or the answer's.
    pub fn route<T, E>(
        &self,
        base: &str,
        mut attempt: impl FnMut(&Target) -> Result<T, Tried<E>>,
    ) -> Result<T, Tried<E>> {
        crate::local_network::request_to(base);
        let Some(conf) = self.conf(base) else {
            let result = attempt(&Target::Internet);
            if matches!(result, Err(Tried::Unreachable(_))) {
                crate::local_network::not_reached(base);
            }
            self.note(base, &result);
            return result;
        };
        let pins: Arc<[[u8; 32]]> = conf.pins.clone().into();
        let (in_use, recent_failure) = {
            let mut states = lock(&self.state);
            let state = states.entry(base.to_string()).or_default();
            let back = state.public_back.swap(false, Ordering::Relaxed);
            if back {
                state.lan = None;
            }
            (
                state.lan,
                state.failed.is_some_and(|at| at.elapsed() < self.retry_after),
            )
        };
        let mut first_failure: Option<Tried<E>> = None;
        let mut order: Vec<Target> = Vec::new();
        if let Some(address) = in_use {
            order.push(Target::Lan {
                address,
                pins: Arc::clone(&pins),
            });
            self.check_public(base);
        }
        order.push(Target::Internet);
        for target in order {
            match attempt(&target) {
                Ok(value) => return Ok(self.reached(base, &target, value)),
                Err(Tried::Answered(err)) => return Err(Tried::Answered(err)),
                Err(unreachable) => {
                    if target == Target::Internet {
                        crate::local_network::not_reached(base);
                    }
                    if target == Target::Internet || first_failure.is_none() {
                        first_failure = Some(unreachable);
                    }
                }
            }
        }
        let failed = || first_failure.unwrap_or_else(|| Tried::Unreachable(format!("{base}: no path")));
        // within the wait after a scan found nothing: offline, the wait counted from that scan, not from this request
        if recent_failure && in_use.is_none() {
            self.set_path(base, Path::Offline);
            return Err(failed());
        }
        match self.scan(base, &conf) {
            Some(Some(address)) => {
                let target = Target::Lan { address, pins };
                match attempt(&target) {
                    Ok(value) => return Ok(self.reached(base, &target, value)),
                    Err(Tried::Answered(err)) => return Err(Tried::Answered(err)),
                    Err(Tried::Unreachable(why)) => tracing::debug!("{base} at {address}: {why}"),
                }
            }
            Some(None) => {}
            // waited for another request's scan past its time (one held up, a name lookup that hangs): the retry wait
            // starts, so the requests after it do not each wait as long, and the local address in use is left alone;
            // the scan, when it ends with an address, clears the wait (`reached`)
            None => {
                let mut states = lock(&self.state);
                let state = states.entry(base.to_string()).or_default();
                state.failed = Some(Instant::now());
                state.path = Path::Offline;
                return Err(failed());
            }
        }
        self.offline(base);
        Err(failed())
    }

    /// The local address of `base` that answers with a pinned key (`Some(None)`: none), by one scan at a time: a
    /// request that comes while one runs waits for its result, and gets `None` when that takes past [`SCAN_WAIT`].
    fn scan(&self, base: &str, conf: &LanConf) -> Option<Option<SocketAddr>> {
        let (scan, leads) = {
            let mut scans = lock(&self.scans);
            match scans.get(base) {
                Some(scan) => (Arc::clone(scan), false),
                None => {
                    let scan = Arc::new(Scan::default());
                    scans.insert(base.to_string(), Arc::clone(&scan));
                    (scan, true)
                }
            }
        };
        if !leads {
            let found = lock(&scan.found);
            let (found, _) = scan
                .ready
                .wait_timeout_while(found, SCAN_WAIT, |found| found.is_none())
                .unwrap_or_else(std::sync::PoisonError::into_inner);
            return *found;
        }
        // stores a result, wakes the waiters and lets the next scan start however this one ends, a panic included
        let guard = ScanGuard {
            routes: self,
            base,
            scan: &scan,
        };
        let found = self.find(base, conf);
        *lock(&scan.found) = Some(found);
        drop(guard);
        Some(found)
    }

    /// The listed addresses of `conf`, then those DNS-SD finds, raced: the first that answers with a pinned key. None while
    /// the person has not let the app use the local network ([`crate::local_network`]).
    fn find(&self, base: &str, conf: &LanConf) -> Option<SocketAddr> {
        if !crate::local_network::may_search() {
            return None;
        }
        let listed = candidates(conf, default_port(base));
        if let Some(found) = self.race(&listed, &conf.pins) {
            return Some(found);
        }
        let mut discovered: Vec<SocketAddr> = (self.discover)(&conf.pins)
            .into_iter()
            .filter(|address| !listed.contains(address))
            .collect();
        discovered.truncate(DISCOVERED);
        self.race(&discovered, &conf.pins)
    }

    /// Probe `addresses` each on a thread of its own, started [`STAGGER`] apart in their order: the first that answers
    /// with one of `pins`. Probes not yet started when one answered are not made; those running finish on their own.
    fn race(&self, addresses: &[SocketAddr], pins: &[[u8; 32]]) -> Option<SocketAddr> {
        if addresses.is_empty() {
            return None;
        }
        let (sender, results) = mpsc::channel::<Option<SocketAddr>>();
        let won = Arc::new(AtomicBool::new(false));
        let pins: Arc<[[u8; 32]]> = pins.into();
        for (at, address) in addresses.iter().copied().enumerate() {
            let (sender, won, pins, probe) = (
                sender.clone(),
                Arc::clone(&won),
                Arc::clone(&pins),
                Arc::clone(&self.probe),
            );
            let start = Instant::now() + STAGGER * u32::try_from(at).unwrap_or(u32::MAX);
            let spawned = std::thread::Builder::new()
                .name("client-lan-probe".to_string())
                .spawn(move || {
                    while !won.load(Ordering::Relaxed) && Instant::now() < start {
                        std::thread::sleep(Duration::from_millis(25));
                    }
                    let answered = !won.load(Ordering::Relaxed) && probe(address, &pins);
                    let _ = sender.send(answered.then_some(address));
                });
            if let Err(err) = spawned {
                tracing::debug!("A probe of {address} did not start: {err}");
            }
        }
        drop(sender);
        // every probe has had its start and its whole handshake by then: one that hangs past it is left to end alone
        let deadline = Instant::now() + STAGGER * u32::try_from(addresses.len()).unwrap_or(u32::MAX) + HANDSHAKE_LIMIT;
        while let Some(left) = deadline.checked_duration_since(Instant::now()) {
            match results.recv_timeout(left) {
                Ok(Some(address)) => {
                    won.store(true, Ordering::Relaxed);
                    return Some(address);
                }
                Ok(None) => {}
                Err(_) => break,
            }
        }
        won.store(true, Ordering::Relaxed);
        None
    }

    /// `target` answered for `base`: kept, and a local address remembered.
    fn reached<T>(&self, base: &str, target: &Target, value: T) -> T {
        let mut states = lock(&self.state);
        let state = states.entry(base.to_string()).or_default();
        state.failed = None;
        match target {
            Target::Internet => {
                if state.lan.take().is_some() {
                    tracing::info!("{base}: reached by its name again");
                }
                state.path = Path::Internet;
            }
            Target::Lan { address, .. } => {
                if state.lan != Some(*address) {
                    tracing::info!("{base}: reached on the LAN at {address}");
                    state.checked = Some(Instant::now());
                }
                state.lan = Some(*address);
                state.path = Path::Lan;
                drop(states);
                self.remember(base, *address);
            }
        }
        value
    }

    /// No path of `base` answered after a scan: the wait before the next scan starts now.
    fn offline(&self, base: &str) {
        let mut states = lock(&self.state);
        let state = states.entry(base.to_string()).or_default();
        state.failed = Some(Instant::now());
        state.lan = None;
        state.path = Path::Offline;
    }

    fn set_path(&self, base: &str, path: Path) {
        lock(&self.state).entry(base.to_string()).or_default().path = path;
    }

    /// The path of `base` as `result` says, for a server with no LAN path.
    fn note<T, E>(&self, base: &str, result: &Result<T, Tried<E>>) {
        let path = match result {
            Err(Tried::Unreachable(_)) => Path::Offline,
            _ => Path::Internet,
        };
        self.set_path(base, path);
    }

    /// Remember `address` first on the accounts of `base`, and save them; nothing when it is first already.
    fn remember(&self, base: &str, address: SocketAddr) {
        let Some(accounts) = self.accounts.as_ref() else {
            return;
        };
        let text = address.to_string();
        let mut accounts = lock(accounts);
        let mut changed = false;
        for account in accounts.on_server(base) {
            if account.remembered_local.first() == Some(&text) {
                continue;
            }
            account.remembered_local.retain(|known| *known != text);
            account.remembered_local.insert(0, text.clone());
            account.remembered_local.truncate(REMEMBERED);
            changed = true;
        }
        if changed {
            if let Err(err) = accounts.save() {
                tracing::warn!("The local address of {base} was not remembered: {err}");
            }
        }
    }

    /// While on a local address, check the public name of `base` on a thread of its own once a minute: a TLS handshake
    /// with it that WebPKI takes, within the LAN's connect time, puts the next try there first.
    fn check_public(&self, base: &str) {
        let (flag, checking) = {
            let mut states = lock(&self.state);
            let state = states.entry(base.to_string()).or_default();
            if state.checked.is_some_and(|at| at.elapsed() < CHECK_EVERY) || state.checking.load(Ordering::Relaxed) {
                return;
            }
            state.checked = Some(Instant::now());
            state.checking.store(true, Ordering::Relaxed);
            (Arc::clone(&state.public_back), Arc::clone(&state.checking))
        };
        // ends the check however it ends, its thread not started included
        let done = CheckDone(checking);
        let Ok(url) = reqwest::Url::parse(base) else {
            return;
        };
        let Some(host) = url.host_str().map(|host| host.trim_matches(['[', ']']).to_string()) else {
            return;
        };
        let port = url.port_or_known_default().unwrap_or(443);
        let checked = std::thread::Builder::new()
            .name("client-lan-check".to_string())
            .spawn(move || {
                let _done = done;
                if public_answers(&host, port) {
                    flag.store(true, Ordering::Relaxed);
                }
            });
        if let Err(err) = checked {
            tracing::debug!("The check of {base}'s name did not start: {err}");
        }
    }

    /// The server `base` answered with the `Date` header `date`: how far its clock is ahead of this device's is kept on
    /// its accounts, when it moved by a minute or more. `now_ms` is this device's time.
    pub(crate) fn answered_at(&self, base: &str, date: &str, now_ms: i64) {
        let (Some(accounts), Ok(date)) = (self.accounts.as_ref(), jiff::fmt::rfc2822::parse(date)) else {
            return;
        };
        let offset = date.timestamp().as_millisecond() - now_ms;
        let mut accounts = lock(accounts);
        let mut changed = false;
        for account in accounts.on_server(base) {
            if account
                .clock_offset_ms
                .is_none_or(|kept| kept.abs_diff(offset) >= CLOCK_MOVED_MS)
            {
                account.clock_offset_ms = Some(offset);
                changed = true;
            }
        }
        if changed {
            if let Err(err) = accounts.save() {
                tracing::warn!("The clock of {base} was not kept: {err}");
            }
        }
    }

    /// What the server `base` said of its LAN path in a client config (`server.features.lan`, `lan` null when it said
    /// nothing, which changes nothing): the pins and announced addresses kept on its accounts. The pins change only by
    /// an answer over the public name (`over_lan` false); over a local address, whose key is a pinned one, only the
    /// addresses. They become exactly those of its list `pins` (at most [`PINS`]); a server that names one `pin` and no
    /// list adds it to those still good; `lan: {}`, its word that the path is off, drops them; anything else, a list
    /// with nothing usable in it included, leaves them. New pins leave the remembered addresses alone: behind a load
    /// balancer each node may answer with its own. Saved when it changed.
    pub fn learn(&self, base: &str, lan: &serde_json::Value, over_lan: bool) {
        let Some(accounts) = self.accounts.as_ref() else {
            return;
        };
        // no `lan` at all (a server from before, or an answer that did not carry it) changes nothing; `lan: {}` with no
        // pin is the server's word that its LAN path is off
        if !lan.is_object() {
            return;
        }
        let pin_of = |value: &serde_json::Value| value.as_str().and_then(parse_hex).map(|pin| hex(&pin));
        let one = pin_of(&lan["pin"]);
        let mut listed: Vec<String> = Vec::new();
        for pin in lan["pins"].as_array().into_iter().flatten().filter_map(pin_of) {
            if listed.len() < PINS && !listed.contains(&pin) {
                listed.push(pin);
            }
        }
        let off = lan.as_object().is_some_and(serde_json::Map::is_empty);
        let now = now_secs();
        let announced: Vec<String> = lan["addresses"]
            .as_array()
            .map(|list| {
                list.iter()
                    .filter_map(|value| value.as_str())
                    .take(LISTED)
                    .map(str::to_string)
                    .collect()
            })
            .unwrap_or_default();
        let mut accounts = lock(accounts);
        let mut changed = false;
        for account in accounts.on_server(base) {
            if !over_lan {
                if off {
                    if !account.pins.is_empty() {
                        tracing::info!("{base}: no LAN path any more");
                        changed = true;
                    }
                    account.pins.clear();
                    account.pin_dates.clear();
                } else if !listed.is_empty() {
                    changed |= confirm(account, &listed, now);
                } else if let Some(pin) = &one {
                    let good = account.good_pins(now);
                    let mut pins = vec![pin.clone()];
                    pins.extend(good.iter().map(hex).filter(|known| known != pin));
                    pins.truncate(PINS);
                    changed |= confirm_one(account, pins, pin, now);
                }
            }
            if !(announced.is_empty() && over_lan) {
                // what the server says here is newer than what its radio said before
                if account.server_local != announced || !account.mesh_local.is_empty() {
                    account.server_local.clone_from(&announced);
                    account.mesh_local.clear();
                    changed = true;
                }
            }
        }
        if changed {
            if let Err(err) = accounts.save() {
                tracing::warn!("The LAN path of {base} was not kept: {err}");
            }
        }
    }

    /// The server `base`'s local addresses as its radio said them over the mesh (`Here: ...`, the `where` answer, sent
    /// unasked when they change: plans/archive/Chat-Mesh.md §4.8, CM15): kept beside its announced addresses on
    /// its accounts that have a good pin, so the next scan tries them at once (a scan that found nothing is not waited
    /// out), those in the private ranges only ([`candidates`]). The pin is checked on use as always; an account with no
    /// pin never leaves the public name and takes nothing. True when an account took them.
    pub fn heard_by_mesh(&self, base: &str, addresses: &[String]) -> bool {
        let Some(accounts) = self.accounts.as_ref() else {
            return false;
        };
        let addresses: Vec<String> = addresses
            .iter()
            .map(|address| address.trim().to_string())
            .filter(|address| !address.is_empty())
            .take(LISTED)
            .collect();
        if addresses.is_empty() {
            return false;
        }
        let now = now_secs();
        let mut accounts = lock(accounts);
        let mut taken = false;
        let mut changed = false;
        for account in accounts.on_server(base) {
            if account.good_pins(now).is_empty() {
                continue;
            }
            taken = true;
            if account.mesh_local != addresses {
                account.mesh_local.clone_from(&addresses);
                changed = true;
            }
        }
        if changed {
            if let Err(err) = accounts.save() {
                tracing::warn!("The local addresses of {base} heard by mesh were not kept: {err}");
            }
        }
        drop(accounts);
        if taken {
            if let Some(state) = lock(&self.state).get_mut(base) {
                state.failed = None;
            }
        }
        taken
    }

    /// The user changed the local addresses entered for `base`: the next request scans them at once, not after the
    /// wait that follows a scan that found nothing.
    pub fn addresses_changed(&self, base: &str) {
        if let Some(state) = lock(&self.state).get_mut(base) {
            state.failed = None;
        }
    }

    /// The HTTP client of a local address whose key is one of `pins`, with `timeout` for a whole request: made once.
    ///
    /// # Errors
    ///
    /// Returns an error when the client cannot be made.
    pub(crate) fn lan_client(&self, pins: &[[u8; 32]], timeout: Duration) -> Result<reqwest::blocking::Client, Error> {
        let key = (pins.to_vec(), timeout);
        if let Some(client) = lock(&self.clients).get(&key) {
            return Ok(client.clone());
        }
        let tls = moqui_lib::lan::client_config(pins).map_err(|err| Error::new(format!("LAN TLS: {err}")))?;
        // a server's older set of pins (one it shares a pin with) is not used again
        // no outbound address guard (moqui_lib::http): a local address by design, of a server whose key is pinned
        let client = reqwest::blocking::Client::builder()
            .use_preconfigured_tls(tls)
            .http1_only()
            .redirect(reqwest::redirect::Policy::none())
            .timeout(timeout)
            .connect_timeout(LAN_CONNECT)
            .user_agent(crate::outdated::USER_AGENT)
            .build()
            .map_err(|err| Error::new(format!("LAN HTTP client: {err}")))?;
        let mut clients = lock(&self.clients);
        clients.retain(|(kept, _), _| !kept.iter().any(|pin| pins.contains(pin)));
        clients.insert(key, client.clone());
        Ok(client)
    }
}

/// Unix seconds now.
pub(crate) fn now_secs() -> u64 {
    std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map_or(0, |since| since.as_secs())
}

/// Make `pins` the pins of `account`, all named by the server at `now`: whether anything changed that is to be saved.
/// Another order of the same pins changes nothing (nodes behind one name may each put their own first).
fn confirm(account: &mut Account, pins: &[String], now: u64) -> bool {
    let due = |named: Option<&u64>| named.is_none_or(|named| now.abs_diff(*named) >= DATED_EVERY);
    let same = account.pins.len() == pins.len() && pins.iter().all(|pin| account.pins.contains(pin));
    let changed = !same || pins.iter().any(|pin| due(account.pin_dates.get(pin)));
    if changed {
        account.pins = pins.to_vec();
        account.pin_dates = pins.iter().map(|pin| (pin.clone(), now)).collect();
    }
    changed
}

/// Make `pins` the pins of `account`, of which the server named `pin` alone at `now`: the others keep their dates.
fn confirm_one(account: &mut Account, pins: Vec<String>, pin: &str, now: u64) -> bool {
    let named = account.pin_dates.get(pin).copied();
    let changed = account.pins != pins || named.is_none_or(|named| now.abs_diff(named) >= DATED_EVERY);
    if changed {
        account.pin_dates.retain(|known, _| pins.contains(known));
        account.pin_dates.insert(pin.to_string(), now);
        account.pins = pins;
    }
    changed
}

/// Whether `address` answers a TLS handshake with one of `pins` and the ALPN `moqui-lan/1`, within [`LAN_CONNECT`].
fn probe(address: SocketAddr, pins: &[[u8; 32]]) -> bool {
    let Ok(config) = moqui_lib::lan::client_config(pins) else {
        return false;
    };
    let name = rustls::pki_types::ServerName::IpAddress(address.ip().into());
    handshake(address, config, name, HANDSHAKE_LIMIT)
}

/// Whether the public name `host` answers a TLS handshake that the OS trust store takes, within [`LAN_CONNECT`].
fn public_answers(host: &str, port: u16) -> bool {
    use rustls_platform_verifier::BuilderVerifierExt;
    let built = rustls::ClientConfig::builder_with_provider(Arc::new(rustls::crypto::aws_lc_rs::default_provider()))
        .with_safe_default_protocol_versions()
        .ok()
        .and_then(|builder| builder.with_platform_verifier().ok())
        .map(|builder| builder.with_no_client_auth());
    let Some(config) = built else {
        return false;
    };
    #[cfg(debug_assertions)]
    let config = moqui_lib::dev_ca::platform_config().ok().flatten().unwrap_or(config);
    let Ok(name) = rustls::pki_types::ServerName::try_from(host.to_string()) else {
        return false;
    };
    (host, port).to_socket_addrs().is_ok_and(|mut addresses| {
        addresses.any(|address| handshake(address, config.clone(), name.clone(), HANDSHAKE_LIMIT))
    })
}

/// Whether a TLS handshake with `address` as `name` on `config` completes within `limit` in all, each read and write
/// within what is left of it and never more than [`LAN_CONNECT`]: a host that answers a byte at a time does not hold it.
fn handshake(
    address: SocketAddr,
    config: rustls::ClientConfig,
    name: rustls::pki_types::ServerName<'static>,
    limit: Duration,
) -> bool {
    let deadline = Instant::now() + limit;
    let Ok(tcp) = TcpStream::connect_timeout(&address, LAN_CONNECT.min(limit)) else {
        return false;
    };
    let Ok(mut connection) = rustls::ClientConnection::new(Arc::new(config), name) else {
        return false;
    };
    let mut io = Deadlined { tcp, deadline };
    while connection.is_handshaking() {
        if connection.complete_io(&mut io).is_err() {
            return false;
        }
    }
    io.deadline = Instant::now() + Duration::from_millis(200);
    connection.send_close_notify();
    let _ = connection.complete_io(&mut io);
    true
}

/// A TCP stream whose every read and write ends by `deadline`: each is given what is left of it (at most
/// [`LAN_CONNECT`]) and fails as timed out once it has passed, so a whole exchange, not one read, is bounded.
struct Deadlined {
    tcp: TcpStream,
    deadline: Instant,
}

impl Deadlined {
    /// The time left, or the error of a deadline passed.
    fn left(&self) -> std::io::Result<Duration> {
        self.deadline
            .checked_duration_since(Instant::now())
            .filter(|left| !left.is_zero())
            .map(|left| left.min(LAN_CONNECT))
            .ok_or_else(|| std::io::Error::new(std::io::ErrorKind::TimedOut, "the handshake's time is up"))
    }
}

impl std::io::Read for Deadlined {
    fn read(&mut self, buf: &mut [u8]) -> std::io::Result<usize> {
        let left = self.left()?;
        self.tcp.set_read_timeout(Some(left))?;
        std::io::Read::read(&mut self.tcp, buf)
    }
}

impl std::io::Write for Deadlined {
    fn write(&mut self, buf: &[u8]) -> std::io::Result<usize> {
        let left = self.left()?;
        self.tcp.set_write_timeout(Some(left))?;
        std::io::Write::write(&mut self.tcp, buf)
    }

    fn flush(&mut self) -> std::io::Result<()> {
        std::io::Write::flush(&mut self.tcp)
    }
}

/// The local addresses to try for `conf`, in order: those that answered before, those entered, those the server
/// announced, those its radio said; each once, `port` where one gives none, at most [`LISTED`] of them read and as many
/// addresses given. A name is looked up (a site's DNS may answer it with the internet down); one that does not resolve
/// is passed over. What a radio said counts only where it is, or resolves to, an address of a private range
/// ([`on_site`]).
pub(crate) fn candidates(conf: &LanConf, port: u16) -> Vec<SocketAddr> {
    let mut out: Vec<SocketAddr> = Vec::new();
    let known = conf.remembered.iter().chain(&conf.entered).chain(&conf.announced);
    let texts = known
        .map(|text| (text, false))
        .chain(conf.heard.iter().map(|text| (text, true)));
    for (text, by_radio) in texts.take(LISTED) {
        for address in resolve(text, port) {
            if (!by_radio || on_site(address.ip())) && !out.contains(&address) {
                out.push(address);
            }
        }
    }
    out.truncate(LISTED);
    out
}

/// Whether `ip` is of a private, link-local or unique local range, as a site's own network has.
fn on_site(ip: IpAddr) -> bool {
    match ip.to_canonical() {
        IpAddr::V4(v4) => v4.is_private() || v4.is_link_local(),
        IpAddr::V6(v6) => (v6.segments()[0] & 0xfe00) == 0xfc00 || (v6.segments()[0] & 0xffc0) == 0xfe80,
    }
}

/// The socket addresses of `text` (`ip`, `ip:port`, `[v6]:port`, `name`, `name:port`), `port` where it gives none.
pub(crate) fn resolve(text: &str, port: u16) -> Vec<SocketAddr> {
    let text = text.trim();
    if text.is_empty() {
        return Vec::new();
    }
    if let Ok(address) = text.parse::<SocketAddr>() {
        return vec![address];
    }
    if let Ok(ip) = text.trim_start_matches('[').trim_end_matches(']').parse::<IpAddr>() {
        return vec![SocketAddr::new(ip, port)];
    }
    let (host, port) = match text.rsplit_once(':') {
        Some((host, given)) => match given.parse::<u16>() {
            Ok(given) => (host, given),
            Err(_) => (text, port),
        },
        None => (text, port),
    };
    (host, port)
        .to_socket_addrs()
        .map(Iterator::collect)
        .unwrap_or_default()
}

/// The port of `base`, 443 when it names none.
pub(crate) fn default_port(base: &str) -> u16 {
    reqwest::Url::parse(base)
        .ok()
        .and_then(|url| url.port_or_known_default())
        .unwrap_or(443)
}

/// The URL of `path` on `base` at the local `address`: the base's path kept, its host and port replaced.
///
/// # Errors
///
/// Returns an error when `base` does not parse.
pub(crate) fn lan_url(base: &str, address: SocketAddr, path: &str) -> Result<String, Error> {
    let url = reqwest::Url::parse(base).map_err(|err| Error::new(format!("{base}: {err}")))?;
    Ok(format!("https://{address}{}{path}", url.path().trim_end_matches('/')))
}

/// The `Host` a request to `base` names: its host and port as configured.
pub(crate) fn host_of(base: &str) -> String {
    reqwest::Url::parse(base)
        .ok()
        .and_then(|url| {
            let host = url.host_str()?.to_string();
            Some(url.port().map_or_else(|| host.clone(), |port| format!("{host}:{port}")))
        })
        .unwrap_or_default()
}

/// The local addresses of `account` as the shell shows them (plans/archive/Chat-Mesh.md §4.8): `entered` by the user
/// (for a routed network with no multicast), `announced` by its server (over its name, or over the mesh), `remembered`
/// (those that answered with the pinned key, the last first) and `pinned`, false until the account learned a pin over
/// the public name and once its last ended: with none it never uses a local address.
#[must_use]
pub fn addresses_of(account: &Account) -> serde_json::Value {
    let mut announced = account.server_local.clone();
    for address in &account.mesh_local {
        if !announced.contains(address) {
            announced.push(address.clone());
        }
    }
    serde_json::json!({
        "entered": account.local_addresses,
        "announced": announced,
        "remembered": account.remembered_local,
        "pinned": !account.good_pins(now_secs()).is_empty(),
    })
}

/// What keeps the device taking multicast while a DNS-SD browse runs, set by the host where the platform drops it
/// otherwise ([`set_multicast_hold`]): the hold it gives is dropped when the browse ends.
pub type MulticastHold = Box<dyn Fn() -> Option<Box<dyn Send>> + Send + Sync>;

static MULTICAST_HOLD: OnceLock<MulticastHold> = OnceLock::new();

/// Set what holds multicast open for [`discover`], once for the process: Android delivers multicast to an app only
/// while it holds a `WifiManager.MulticastLock` (plans/archive/Chat-Mesh.md §4.8). False when one was set already. With
/// none (the desktop) a browse takes nothing.
pub fn set_multicast_hold(hold: MulticastHold) -> bool {
    MULTICAST_HOLD.set(hold).is_ok()
}

/// The addresses DNS-SD finds within `wait` for a server whose key is one of `pins`: each `_moqui._tcp` answer whose
/// TXT fingerprint is a pin, with its port, IPv4 first, at most [`DISCOVERED`]. None when the responder cannot start
/// (logged at debug).
#[must_use]
pub fn discover(pins: &[[u8; 32]], wait: Duration) -> Vec<SocketAddr> {
    // held to the end of the browse
    let _multicast = MULTICAST_HOLD.get().and_then(|hold| hold());
    let daemon = match mdns_sd::ServiceDaemon::new() {
        Ok(daemon) => daemon,
        Err(err) => {
            tracing::debug!("DNS-SD did not start: {err}");
            return Vec::new();
        }
    };
    let mut found = Vec::new();
    match daemon.browse(moqui_lib::lan::SERVICE_TYPE) {
        Ok(events) => {
            let until = Instant::now() + wait;
            while let Some(left) = until.checked_duration_since(Instant::now()) {
                let Ok(event) = events.recv_timeout(left) else {
                    break;
                };
                if let mdns_sd::ServiceEvent::ServiceResolved(service) = event {
                    let properties = service
                        .txt_properties
                        .iter()
                        .map(|property| (property.key(), property.val_str()));
                    if !moqui_lib::lan::fingerprint_in(properties).is_some_and(|key| pins.contains(&key)) {
                        continue;
                    }
                    for ip in &service.addresses {
                        let address = SocketAddr::new(ip.to_ip_addr(), service.port);
                        let link_local =
                            matches!(address.ip(), IpAddr::V6(v6) if (v6.segments()[0] & 0xffc0) == 0xfe80);
                        if !link_local && !found.contains(&address) {
                            found.push(address);
                        }
                    }
                }
            }
        }
        Err(err) => tracing::debug!("DNS-SD browse: {err}"),
    }
    let _ = daemon.shutdown();
    // IPv4 first: an IPv6 address of the LAN is often not routed
    found.sort_by_key(SocketAddr::is_ipv6);
    found.truncate(DISCOVERED);
    found
}

#[cfg(test)]
#[path = "lan_tests.rs"]
mod tests;
