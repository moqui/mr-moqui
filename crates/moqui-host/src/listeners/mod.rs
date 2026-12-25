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

//! The listener registry (plans/archive/Runtime-Config.md §3.1, §8.1): one entry for each listener, in a fixed order, and one
//! reconcile that compares what the running conf wants of each with what runs and starts, stops, binds again or applies
//! in place to match. The boot runs it in four staged passes ([`Stage`]); after the start a conf reload, a single
//! setting, a signal or a person asks for a pass through [`Registry::request`], which the `moqui-listeners` thread runs
//! ([`worker`]); the process stop stops each entry in its [`StopPhase`], in its turn ([`Listener::stop_rank`]). Each
//! action records the listener's startup report row with the time and the cause, so System Home shows the state now.
//!
//! A pass runs only on a plain thread with no ExecutionContext entered (the boot thread, a `spawn_blocking` thread of
//! `http::listen`, the worker): a listener's start may bind on a runtime ([`worker::on_runtime`]) and some listeners'
//! drops block or drop their own runtimes, which stalls or panics on an async thread. Core reaches the registry through
//! its `moqui_core::listeners` slot ([`control`]).

mod cluster;
pub(crate) mod control;
#[cfg(feature = "edge")]
mod edge;
mod entry;
#[cfg(feature = "rtc")]
mod media;
#[cfg(not(feature = "rtc"))]
#[path = "media_off.rs"]
mod media;
#[cfg(feature = "sip")]
mod sip;
#[cfg(not(feature = "sip"))]
#[path = "sip_off.rs"]
mod sip;
#[cfg(feature = "inbound-smtp")]
mod smtp;
#[cfg(not(feature = "inbound-smtp"))]
#[path = "smtp_off.rs"]
mod smtp;
#[cfg(feature = "ssh")]
mod ssh;
#[cfg(feature = "rtc")]
mod turn;
#[cfg(not(feature = "rtc"))]
#[path = "turn_off.rs"]
mod turn;
mod web;
pub(crate) mod worker;
#[cfg(feature = "xmpp")]
mod xmpp;
#[cfg(not(feature = "xmpp"))]
#[path = "xmpp_off.rs"]
mod xmpp;
#[cfg(all(feature = "xmpp", feature = "edge"))]
mod xmpp_s2s;

use std::fmt::Debug;
use std::net::SocketAddr;
use std::panic::{catch_unwind, AssertUnwindSafe};
use std::path::PathBuf;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{mpsc, Arc, Mutex};
use std::time::{Duration, Instant};

use moqui_core::context::{ExecutionContext, ExecutionContextFactory};
use moqui_core::listeners::{Action, Cause, ListenerInfo, Outcome, ReconcileRequest};
use moqui_core::startup::{Section, State};
use moqui_lib::error::Error;
use moqui_lib::sync::lock;

use crate::port_check::Target;
use crate::ListenBind;

pub(crate) use cluster::follow_membership as follow_cluster_membership;
use entry::{Entry, Slot, Stopping};
pub(crate) use web::{HTTP, HTTPS};

/// How long a listener turned off while the server runs gives the requests in flight before its connections end; the
/// process stop keeps `web-protection/connections@shutdown-timeout` (plans/archive/Runtime-Config.md §6).
pub(crate) const LIVE_STOP_GRACE: Duration = Duration::from_secs(5);

/// How long a stop waits past its grace, by default, for the listener to report it finished; one still not finished is
/// dropped, which ends what is left ([`Listener::stop_margin`]).
pub(crate) const STOP_MARGIN: Duration = Duration::from_secs(2);

/// How often a pass runs again while a live listener is Failed or was Skipped for a busy port, so a port let go is
/// taken without another change to ask for a pass (as the edge tunnels retry theirs).
const RETRY_EVERY: Duration = Duration::from_secs(30);

/// The cause of the pass [`RETRY_EVERY`] runs.
const RETRY: &str = "retry";

/// The cause of the one pass a pass asks for at once when an entry of it let go of what it held and it leaves an entry
/// failing ([`follow_up`]): a port the failing one could not take may be free now (plans/archive/Runtime-Config.md RC11-c).
const FOLLOW_UP: &str = "follow-up";

/// What ends a stopping listener's connections now, also once its stop has begun with a grace
/// ([`Running::end_now`]).
pub(crate) type EndNow = Arc<dyn Fn() + Send + Sync>;

/// How long a stop the registry begins gives the connections: none for the process stop and "end connections now",
/// as before the registry, a live stop its grace.
#[cfg_attr(
    not(any(
        test,
        feature = "ssh",
        feature = "inbound-smtp",
        feature = "edge",
        feature = "xmpp",
        feature = "rtc"
    )),
    allow(dead_code)
)]
pub(crate) fn grace_of(how: StopHow) -> Option<Duration> {
    match how {
        StopHow::Process | StopHow::Now => None,
        StopHow::Grace(grace) => Some(grace),
    }
}

/// Whether a bind of `new` (a host and port) would collide with `old` while it is bound: the same port, not one of the
/// kernel's choosing, on the same host or with either on every address; a host that is a name is taken to collide.
#[cfg_attr(
    not(any(test, feature = "ssh", feature = "inbound-smtp", feature = "xmpp", feature = "rtc")),
    allow(dead_code)
)]
pub(crate) fn host_overlaps(old: (&str, u16), new: (&str, u16)) -> bool {
    if old.1 != new.1 || old.1 == 0 {
        return false;
    }
    match (old.0.parse::<std::net::IpAddr>(), new.0.parse::<std::net::IpAddr>()) {
        (Ok(old), Ok(new)) => old == new || old.is_unspecified() || new.is_unspecified(),
        _ => true,
    }
}

/// Whether each of `needed` (a port for each listener, one port twice for two transports) is in `busy`, the ports the
/// start check found busy, each counted once: a listener of several ports is left out at boot only when all are.
#[cfg_attr(not(any(test, feature = "rtc")), allow(dead_code))]
pub(crate) fn all_busy(needed: &[u16], busy: &[u16]) -> bool {
    let mut left = busy.to_vec();
    needed
        .iter()
        .all(|port| match left.iter().position(|busy| busy == port) {
            Some(at) => {
                left.swap_remove(at);
                true
            }
            None => false,
        })
}

/// The boot pass a listener starts in: other boot work sits between them (plans/archive/Runtime-Config.md §3.1).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum Stage {
    /// Before the cluster starts: SSH, whose address and fingerprint this member's row carries.
    BeforeCluster,
    /// After `cluster::start`: the cluster port.
    ClusterPort,
    /// Call media, TURN, SIP, XMPP and SMTP, after the cluster so they register under its instance id.
    Comms,
    /// HTTP, HTTPS and gRPC, once `http::listen` has built the router.
    Web,
}

/// Where in the process stop a listener stops, in today's order: the web listeners first, then the ones that must stop
/// before the factory, then the rest after it.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum StopPhase {
    /// HTTP, HTTPS and gRPC, before the axum runtime stops.
    Web,
    /// XMPP, SIP, call media and TURN (call media's and SIP's last acts deregister their nodes and end their calls,
    /// through the services).
    BeforeFactory,
    /// SMTP, SSH and the cluster port, after the factory stops.
    AfterFactory,
}

/// The entries a pass covers.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum Scope {
    /// The entries of one boot stage.
    Stage(Stage),
    /// Every entry.
    All,
}

impl Scope {
    fn covers(self, stage: Stage) -> bool {
        match self {
            Self::Stage(only) => only == stage,
            Self::All => true,
        }
    }
}

/// How a running listener stops.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum StopHow {
    /// The process is stopping: the listener's own shutdown, as today.
    Process,
    /// Turned off while running: no new connections, `Duration` for the requests in flight, then its connections end.
    Grace(Duration),
    /// Turned off with "End connections now": its connections end at once.
    Now,
}

/// What the running conf wants of a listener.
#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) enum Wanted<B, P> {
    /// Running with these settings: `bind` needs a new bind when it changes, `in_place` applies to what runs.
    On { bind: B, in_place: P },
    /// Off, with the setting that keeps it off.
    Off(String),
    /// On, but missing or wrong in something it needs (plans/archive/Runtime-Config.md §3.2: SMTP with no allowed addresses,
    /// XMPP with no domain, SIP or TURN with call media off): nothing runs, and its row is Failed naming it.
    #[cfg_attr(
        not(any(test, feature = "inbound-smtp", feature = "xmpp", feature = "rtc")),
        allow(dead_code)
    )]
    Failed(String),
    /// Configured but not tried: its port was busy at the start check. RC0's wrapped starts record it themselves.
    #[cfg_attr(not(test), allow(dead_code))]
    Skipped(String),
    /// Not yet: a web listener before the router exists.
    NotYet,
}

/// A listener the registry starts and stops (plans/archive/Runtime-Config.md §8.1). Its settings are split into what needs a
/// new bind ([`Listener::Bind`]: address, port, TLS files, protocol) and what applies in place ([`Listener::InPlace`]:
/// limits, access policy), each one comparable value.
pub(crate) trait Listener: Send + 'static {
    type Bind: Clone + PartialEq + Debug + Send;
    type InPlace: Clone + PartialEq + Debug + Send;
    type Run: Running<Self::InPlace> + 'static;

    /// Its name in the startup report (`SSH`, `HTTPS`).
    fn name(&self) -> &'static str;
    fn stage(&self) -> Stage;
    fn stop_phase(&self) -> StopPhase;
    /// Whether a pass after the start changes it. Until its phase makes it live its changes wait for a restart: a pass
    /// only notes them as pending.
    fn live(&self) -> bool {
        false
    }
    /// Whether its failed start at boot stops the boot: HTTP on an address its caller named; none of the others since
    /// the cluster port became optional (plans/archive/Runtime-Config.md §6, RC6).
    fn fatal_at_boot(&self) -> bool {
        false
    }
    /// Its turn within its stop phase: a lower rank finishes stopping before a higher rank begins, and the listeners
    /// of one rank stop together, in the order they were added. Today's order is XMPP, SIP, call media (SIP's legs are
    /// in call media), then TURN before the factory, and SMTP, SSH, then the cluster port after it; the web listeners
    /// stop together.
    fn stop_rank(&self) -> u8 {
        0
    }
    /// The startup report rows its own start records beside its row (call media recorded `TURN` before RC8 split it
    /// out; none does now): a stop records them off with its own, and each change sets their cause.
    fn extra_rows(&self) -> &'static [&'static str] {
        &[]
    }
    /// The conf settings it reads.
    fn selectors(&self) -> &'static [&'static str];
    /// What the running conf wants of it now.
    fn wanted(&self, ctx: &Ctx) -> Wanted<Self::Bind, Self::InPlace>;
    /// Bind and start serving. `Ok(None)`: a wrapped start of today found it off and recorded why itself (the RC0
    /// wrappers only). A failed bind is explained with the port check's text (`port_check::explain`); the error of one
    /// that is fatal at boot is the boot's own.
    fn start(&self, ctx: &Ctx, bind: &Self::Bind, in_place: &Self::InPlace) -> Result<Option<Self::Run>, Error>;
    /// Whether `new` would collide with `old` while both are bound (the same port, a wildcard and a specific address),
    /// so the old must stop before the new binds.
    fn overlaps(&self, old: &Self::Bind, new: &Self::Bind) -> bool;
    /// Begin to stop `run` before `next` binds where they overlap ([`Listener::overlaps`]): all of it by default. A
    /// listener of several ports stops only those `next` collides with, and its start takes over the rest (the edge
    /// tunnels).
    fn stop_for(&self, run: &mut Self::Run, how: StopHow, _next: &Self::Bind) {
        run.begin_stop(how);
    }
    /// What depends on it while it runs (the edge SSH tunnel, the cluster's SSH transport): turned off, it ends them
    /// too, which a pass after the start logs.
    fn dependents(&self, _ctx: &Ctx) -> Vec<String> {
        Vec::new()
    }
    /// The listeners it runs on (SIP and TURN on call media): "end connections now" asked of one of them ends its
    /// connections at once too, as they are carried by it, also while its stop drains ([`Draining`]).
    fn depends_on(&self) -> &'static [&'static str] {
        &[]
    }
    /// How long its stop may take past its grace before the registry gives up waiting and drops it ([`STOP_MARGIN`] by
    /// default): longer for one whose stop does its own work after the grace (call media ends its calls, the SIP engine
    /// hangs its calls up), so a stop that runs as it should is not logged as one that did not finish.
    fn stop_margin(&self) -> Duration {
        STOP_MARGIN
    }
    /// The port `bind` takes, for the pre-check of a change and to name a pending bind.
    fn target(&self, bind: &Self::Bind) -> Option<Target>;
    /// Tell readers outside the registry what it does now, after each action, from what the registry knows rather than
    /// from its row's words (HTTPS tells ACME whether it can answer a challenge). Nothing by default.
    fn published(&self, _ctx: &Ctx, _now: Now<'_, Self::InPlace>) {}
}

/// What a listener does now, as [`Listener::published`] is told it.
pub(crate) enum Now<'a, P> {
    /// No pass has acted on it yet.
    NotYet,
    /// It runs with these in-place settings.
    Running(&'a P),
    /// It is off (or skipped), for the reason its `wanted` gave.
    Off(&'a str),
    /// Its start failed and nothing runs.
    Failed,
}

/// A started listener.
pub(crate) trait Running<P>: Send {
    /// Its state for the startup report row: `On` with the protocol and the bound address.
    fn state(&self) -> State;
    fn address(&self) -> Option<SocketAddr>;
    /// Every address it takes TCP connections on: [`Running::address`], unless it has more, or takes none over TCP.
    fn tcp_addresses(&self) -> Vec<SocketAddr> {
        self.address().into_iter().collect()
    }
    /// Take new in-place settings; new connections use them.
    fn apply(&mut self, _in_place: &P) {}
    /// Begin to stop: no new connections, and the connections end as `how` says. Never waits out the grace.
    fn begin_stop(&mut self, how: StopHow);
    /// What ends its connections now once its stop has begun, for "end connections now" asked while it drains; none
    /// when its stop does not drain.
    fn end_now(&self) -> Option<EndNow> {
        None
    }
    /// Wait up to `wait`, its stop begun, until its port is let go, which a listener that drains does before its
    /// connections finish: a new bind of the same port waits for this, not for the drain. By default, until it finished.
    fn released(&mut self, wait: Duration) -> bool {
        self.finished(wait)
    }
    /// Wait up to `wait` for the stop to finish; false when it did not, and dropping it ends what is left.
    fn finished(&mut self, wait: Duration) -> bool;
    /// The connections it holds, when it counts them.
    fn connections(&self) -> Option<usize> {
        None
    }
    /// What of its bind did not open, when it runs with part of it (the edge tunnels, a port each): the registry keeps
    /// it as its last error, and a later pass starts it again with the same bind, which takes over what runs and opens
    /// the rest. None when all of it runs.
    fn incomplete(&self) -> Option<String> {
        None
    }
    /// Whether it records its own startup report row as its state changes (HTTPS standing by, which binds and closes
    /// as ACME wants it): the registry then sets only the row's cause and never records [`Running::state`] over it.
    fn records_own_row(&self) -> bool {
        false
    }
}

/// The run type of a listener this build does not have (its off stub, as `xmpp_off.rs`): its start records the row as
/// not built and answers none, so none is ever made. RC0 wrapped today's starts in it; none is wrapped now.
#[allow(dead_code, reason = "the off stubs' run type, which their start never makes")]
pub(crate) struct Wrapped<T: Send> {
    _handle: T,
    state: State,
    address: Option<SocketAddr>,
}

impl<T: Send, P> Running<P> for Wrapped<T> {
    fn state(&self) -> State {
        self.state.clone()
    }

    fn address(&self) -> Option<SocketAddr> {
        self.address
    }

    fn begin_stop(&mut self, _how: StopHow) {}

    fn finished(&mut self, _wait: Duration) -> bool {
        true
    }
}

/// The entries the boot starts through the registry, in their fixed order: SSH, the cluster port, call media, TURN and
/// SIP (each of the last two after call media, which it needs, so a pass that turns call media on or off starts or
/// stops them in the same pass), XMPP and SMTP, then on a node that takes edge links its conf tunnel ports (RC8), HTTP,
/// HTTPS and gRPC. HTTP on an address the caller named (`start_server`, `moqui test --serve`) stops the start when it
/// does not bind, as that caller asked for that port.
pub(crate) fn add_boot_entries(registry: &Registry) {
    let named = matches!(registry.0.boot.bind, ListenBind::Address(_));
    #[cfg(feature = "ssh")]
    registry.add(ssh::Ssh);
    registry.add(cluster::Cluster);
    registry.add(media::CallMedia::new());
    registry.add(turn::Turn::new());
    registry.add(sip::Sip::new());
    registry.add(xmpp::Xmpp::new());
    registry.add(smtp::Smtp::new());
    // the edge node's own ports, which only a node that takes links has (plans/archive/Edge-Node2.md §4.3), by the role the
    // edge link starts with (`edge_link::start`); first in the web stage, so a link HTTPS takes is told of them
    #[cfg(feature = "edge")]
    if moqui_core::edge::node_role_kind().takes_links() {
        registry.add(edge::EdgeTunnels::default());
        // its paired nodes' XMPP federation (plans/archive/JMP-Chat.md J4)
        #[cfg(feature = "xmpp")]
        registry.add(xmpp_s2s::EdgeS2s);
    }
    registry.add(web::Http { named });
    registry.add(web::Https);
    #[cfg(feature = "grpc")]
    registry.add(web::Grpc::default());
}

/// The startup report's name of the edge node's XMPP federation (J4), whose address the offer names.
#[cfg(feature = "xmpp")]
pub(crate) const fn xmpp_s2s_name() -> &'static str {
    "XMPP federation (edge)"
}

/// The address each listener of a factory's registry is bound to now, by its row's name, as the registry last published
/// it: what `Server::address`, `https_address` and `listener_address` read, since a listener binds again, stops and
/// starts while the server runs (plans/archive/Runtime-Config.md §8.3); and every address each takes TCP connections on
/// (`Server::tcp_ports`). A factory extension.
#[derive(Default)]
pub(crate) struct Addresses(
    Mutex<std::collections::HashMap<&'static str, SocketAddr>>,
    Mutex<std::collections::HashMap<&'static str, Vec<SocketAddr>>>,
);

impl Addresses {
    /// The address `name` is bound to now, when it runs.
    pub(crate) fn get(&self, name: &str) -> Option<SocketAddr> {
        lock(&self.0).get(name).copied()
    }

    /// The TCP ports of every listener that runs, each once.
    pub(crate) fn tcp_ports(&self) -> Vec<u16> {
        let mut ports: Vec<u16> = lock(&self.1).values().flatten().map(SocketAddr::port).collect();
        ports.sort_unstable();
        ports.dedup();
        ports
    }

    fn set(&self, name: &'static str, address: Option<SocketAddr>, tcp: Vec<SocketAddr>) {
        lock(&self.1).insert(name, tcp);
        let mut addresses = lock(&self.0);
        match address {
            Some(address) => addresses.insert(name, address),
            None => addresses.remove(name),
        };
    }
}

/// What the boot hands every entry.
pub(crate) struct BootInputs {
    pub(crate) bind: ListenBind,
    /// Read by the SSH server's start, for its SFTP root.
    #[cfg_attr(not(feature = "ssh"), allow(dead_code))]
    pub(crate) runtime_dir: PathBuf,
    /// Topics accepted from cluster peers, which the SSH server and the cluster port both take
    /// (`Server::cluster_posts`).
    pub(crate) cluster_posts: Arc<Mutex<Vec<String>>>,
}

/// What an entry reads while a pass runs. RC0's wrapped starts read their settings as they did before the registry,
/// the process-wide `conf_env::setting` among them; the live entries read `conf`, one reading of the factory's running
/// conf for the whole pass, so two servers in one process do not share a value and a pass never sees half of a change
/// of several settings.
pub(crate) struct Ctx<'a> {
    pub(crate) factory: &'a Arc<ExecutionContextFactory>,
    pub(crate) conf: moqui_core::context::ConfSnapshot,
    /// Where a stop begun in the pass leaves what ends its connections now, while it drains ([`Draining`]).
    pub(crate) draining: &'a Arc<Draining>,
    pub(crate) boot: &'a BootInputs,
    /// What `http::listen` built for the web listeners, once it has ([`Registry::install_web`]).
    pub(crate) web: Option<&'a crate::http::WebContext>,
    /// The first cause of the pass; a pass of the worker may merge several ([`Pass::cause`]). gRPC logs its h2c
    /// refusal only at boot; from RC1 an entry reads the start check's busy list only for [`Cause::Boot`].
    #[cfg_attr(not(feature = "grpc"), allow(dead_code))]
    pub(crate) cause: &'a Cause,
}

/// How one pass acts, the same for each entry.
pub(crate) struct Pass<'a> {
    /// A boot pass: every entry acts, live or not, and every row is recorded.
    boot: bool,
    /// False once the registry is shutting down: nothing starts.
    may_start: bool,
    /// The listeners whose connections end at once when they stop.
    end_now: &'a [String],
    /// A person asked for it (`Cause::Request`): it tries again a bind an overlapping rebind could not take
    /// ([`entry`]), which another pass leaves alone so as not to close the bind kept in its place.
    asked: bool,
    /// The text recorded as each changed row's cause: the pass's causes, joined.
    cause: String,
}

/// One entry as last published.
#[derive(Clone)]
struct Published {
    info: ListenerInfo,
    address: Option<SocketAddr>,
}

/// The listeners draining now, by name, with what ends their connections now: outside the entries' lock, so a request
/// to end a listener's connections now acts at once on a stop a pass has begun and is waiting for
/// (plans/archive/Runtime-Config.md §3.1). The names such a request asked for are kept until the worker takes its job into a
/// pass: a pass already running when it came may begin that listener's stop after it, which then ends at once.
#[derive(Default)]
pub(crate) struct Draining {
    stops: Mutex<DrainingNow>,
    next: std::sync::atomic::AtomicU64,
}

#[derive(Default)]
struct DrainingNow {
    /// Each stop draining, with the names that end it now: its listener's, and those of the listeners it runs on
    /// ([`Listener::depends_on`]).
    stops: Vec<(u64, Vec<&'static str>, EndNow)>,
    /// The names of the requests to end now whose jobs no pass has taken yet, once for each.
    asked: Vec<String>,
}

impl Draining {
    /// Keep `end_now` for a stop of listener `name`, which runs on `depends_on`, until the returned guard drops, when
    /// its stop has finished; a request waiting to end any of those names now ends it at once (SIP and TURN when call
    /// media is ended now).
    pub(crate) fn add(
        self: &Arc<Self>,
        name: &'static str,
        depends_on: &[&'static str],
        end_now: EndNow,
    ) -> DrainGuard {
        let id = self.next.fetch_add(1, Ordering::SeqCst);
        let names: Vec<&'static str> = std::iter::once(name).chain(depends_on.iter().copied()).collect();
        let asked = {
            let mut now = lock(&self.stops);
            let asked = now.asked.iter().any(|asked| names.iter().any(|named| named == asked));
            now.stops.push((id, names, Arc::clone(&end_now)));
            asked
        };
        if asked {
            end_now();
        }
        DrainGuard {
            draining: Arc::clone(self),
            id,
        }
    }

    /// A request asks to end `names` now: end the connections of each of them draining now, and remember the names
    /// until its job is taken ([`Draining::taken`]); how many were draining.
    pub(crate) fn end_now(&self, names: &[String]) -> usize {
        let ending: Vec<EndNow> = {
            let mut now = lock(&self.stops);
            now.asked.extend(names.iter().cloned());
            now.stops
                .iter()
                .filter(|(_, ends, _)| ends.iter().any(|end| names.iter().any(|named| named == end)))
                .map(|(_, _, end_now)| Arc::clone(end_now))
                .collect()
        };
        for end_now in &ending {
            end_now();
        }
        ending.len()
    }

    /// A pass took the job of a request to end `names` now: the pass ends them itself from here on.
    pub(crate) fn taken(&self, names: &[String]) {
        let mut now = lock(&self.stops);
        for name in names {
            if let Some(index) = now.asked.iter().position(|asked| asked == name) {
                now.asked.remove(index);
            }
        }
    }
}

/// A draining listener's place in [`Draining`], given up when its stop has finished.
pub(crate) struct DrainGuard {
    draining: Arc<Draining>,
    id: u64,
}

impl Drop for DrainGuard {
    fn drop(&mut self) {
        lock(&self.draining.stops).stops.retain(|(id, _, _)| *id != self.id);
    }
}

/// The registry: a handle that clones share. [`Registry::close`] ends it; until then its entries own what runs.
#[derive(Clone)]
pub(crate) struct Registry(Arc<Inner>);

struct Inner {
    factory: Arc<ExecutionContextFactory>,
    boot: BootInputs,
    /// The one lock, held for a whole pass or stop: nothing starts or stops while another pass runs.
    entries: Mutex<Vec<Box<dyn Entry>>>,
    /// Each entry's state after its last action, index for index with `entries`, so readers never wait on a pass.
    published: Mutex<Vec<Published>>,
    /// Set by [`Registry::stop`] of the web phase under the lock: no pass starts anything after it, so a reload during
    /// the drain cannot start HTTP again.
    shutting_down: AtomicBool,
    worker: Mutex<worker::State>,
    /// What `http::listen` built for the web listeners, set once before the web pass and taken out when the web
    /// phase stops, so it goes with `http::listen` as it did before the registry.
    web: Mutex<Option<Arc<crate::http::WebContext>>>,
    /// The listeners whose stops drain now, which a request ends at once ([`Draining`]).
    draining: Arc<Draining>,
    /// A pass to try a Failed or busy listener again is waiting ([`RETRY_EVERY`]).
    retrying: AtomicBool,
    /// The last pass asks for one more at once ([`follow_up`]).
    follow_up: AtomicBool,
}

impl Registry {
    /// An empty registry for `factory`'s listeners; [`Registry::add`] gives it its entries, in order.
    pub(crate) fn new(factory: Arc<ExecutionContextFactory>, boot: BootInputs) -> Self {
        Self(Arc::new(Inner {
            factory,
            boot,
            entries: Mutex::new(Vec::new()),
            published: Mutex::new(Vec::new()),
            shutting_down: AtomicBool::new(false),
            worker: Mutex::new(worker::State::Idle),
            web: Mutex::new(None),
            draining: Arc::default(),
            retrying: AtomicBool::new(false),
            follow_up: AtomicBool::new(false),
        }))
    }

    /// Give the web entries what `http::listen` built for them, before the web pass; a second is ignored.
    pub(crate) fn install_web(&self, web: crate::http::WebContext) {
        let mut slot = lock(&self.0.web);
        if slot.is_some() {
            tracing::warn!("The web listeners' context was given twice; the first is kept");
        } else {
            *slot = Some(Arc::new(web));
        }
    }

    /// Add `listener` after the entries already added: passes act and stops count from this order.
    pub(crate) fn add<L: Listener>(&self, listener: L) {
        let slot: Box<dyn Entry> = Box::new(Slot::new(listener));
        let mut entries = lock(&self.0.entries);
        let cause = Cause::Boot;
        let web = self.0.web();
        let ctx = self.0.ctx(&cause, web.as_deref());
        lock(&self.0.published).push(Published {
            info: slot.info(&ctx),
            address: None,
        });
        entries.push(slot);
    }

    /// Reconcile the entries `scope` covers, on this plain thread. With [`Cause::Boot`] it is a staged boot pass,
    /// the only kind: it acts on each entry of the stage, live or not, and fails when one that is fatal at boot does
    /// not start (the others still act). Any other pass skips the entries that are not live but for noting what waits
    /// for a restart, and leaves alone those whose boot stage has not run.
    ///
    /// # Errors
    ///
    /// The start error of the first entry that is fatal at boot and did not start, in a boot pass.
    pub(crate) fn run(&self, scope: Scope, cause: Cause) -> Result<Vec<Outcome>, Error> {
        let boot = cause == Cause::Boot;
        let mut entries = lock(&self.0.entries);
        let outcomes = self
            .0
            .pass(&mut entries, scope, std::slice::from_ref(&cause), &[], boot);
        drop(entries);
        after_pass(&self.0);
        outcomes
    }

    /// Ask the worker for a pass over every entry after `delay`, merged with whatever else waits; the receiver gets
    /// its outcomes. A boot or shutdown cause is refused (those passes are the server's own); the receiver reads a
    /// disconnect when the worker has stopped or could not start.
    pub(crate) fn request(
        &self,
        request: ReconcileRequest,
        delay: Duration,
    ) -> mpsc::Receiver<Result<Vec<Outcome>, String>> {
        worker::submit(&self.0, request, delay)
    }

    /// Stop the running entries of `phase` in their turns ([`Listener::stop_rank`]): the entries of one rank each
    /// begin to stop before any is waited on, so their graces run together, and are then dropped on this thread in
    /// the order they were added; the next rank begins once they are. `wait` is the whole phase's, one deadline for
    /// every rank: a listener not finished by then is dropped, which ends what is left. The web phase first marks the
    /// registry shutting down, and last lets go of the web listeners' context.
    pub(crate) fn stop(&self, phase: StopPhase, wait: Duration) {
        debug_assert!(!ExecutionContext::is_entered(), "{PLAIN_THREAD}");
        let mut entries = lock(&self.0.entries);
        if phase == StopPhase::Web {
            self.0.shutting_down.store(true, Ordering::SeqCst);
        }
        let deadline = deadline_after(wait);
        let cause = Cause::Shutdown;
        let web = self.0.web();
        let ctx = self.0.ctx(&cause, web.as_deref());
        let pass = Pass {
            boot: false,
            may_start: false,
            end_now: &[],
            asked: false,
            cause: cause.to_string(),
        };
        let mut ranked: Vec<(u8, usize)> = entries
            .iter()
            .enumerate()
            .filter(|(_, entry)| entry.stop_phase() == phase)
            .map(|(index, entry)| (entry.stop_rank(), index))
            .collect();
        ranked.sort_unstable();
        for turn in ranked.chunk_by(|(first, _), (next, _)| first == next) {
            for &(_, index) in turn {
                entries[index].begin_stop(StopHow::Process);
            }
            for &(_, index) in turn {
                let entry = &mut entries[index];
                let finished = catch_unwind(AssertUnwindSafe(|| entry.finish_stop(&ctx, &pass, deadline)));
                if let Err(panic) = finished {
                    tracing::error!(
                        "The {} listener's stop failed, the others go on: {}",
                        entry.name(),
                        panic_text(panic.as_ref())
                    );
                }
                self.0.publish(index, entry.as_ref(), &ctx);
            }
        }
        if phase == StopPhase::Web {
            // the web listeners' context (the app and its factory, the edge and manager acceptors, the runtime's
            // handle) goes now, with `http::listen`, rather than with the registry after the factory's shutdown
            drop(web);
            drop(lock(&self.0.web).take());
        }
    }

    /// Stop the worker, waiting for a pass it is running, so no pass starts after it. The process stop calls it first.
    pub(crate) fn join_worker(&self) {
        worker::join(&self.0);
    }

    /// End the registry: stop the worker, then drop what still runs, last added first, on this thread (a boot that
    /// failed part way, or what the stops left). Nothing starts after it.
    pub(crate) fn close(&self) {
        debug_assert!(!ExecutionContext::is_entered(), "{PLAIN_THREAD}");
        self.join_worker();
        let mut entries = lock(&self.0.entries);
        self.0.shutting_down.store(true, Ordering::SeqCst);
        let cause = Cause::Shutdown;
        let web = self.0.web();
        let ctx = self.0.ctx(&cause, web.as_deref());
        for (index, entry) in entries.iter_mut().enumerate().rev() {
            let dropped = catch_unwind(AssertUnwindSafe(|| drop(entry.take_running())));
            if let Err(panic) = dropped {
                tracing::error!(
                    "The {} listener panicked as it was dropped, the others go on: {}",
                    entry.name(),
                    panic_text(panic.as_ref())
                );
            }
            self.0.publish(index, entry.as_ref(), &ctx);
        }
    }

    /// The address `name` is bound to while it runs, as last published.
    pub(crate) fn address(&self, name: &str) -> Option<SocketAddr> {
        lock(&self.0.published)
            .iter()
            .find(|published| published.info.name == name)
            .and_then(|published| published.address)
    }

    /// Each entry as last published, in order.
    pub(crate) fn snapshot(&self) -> Vec<ListenerInfo> {
        lock(&self.0.published)
            .iter()
            .map(|published| published.info.clone())
            .collect()
    }
}

/// A registry dropped without [`Registry::close`] (a boot that failed part way) drops what still runs last added first,
/// as the locals of the boot it replaces unwound.
impl Drop for Inner {
    fn drop(&mut self) {
        let entries = self
            .entries
            .get_mut()
            .unwrap_or_else(std::sync::PoisonError::into_inner);
        for entry in entries.iter_mut().rev() {
            let dropped = catch_unwind(AssertUnwindSafe(|| drop(entry.take_running())));
            if let Err(panic) = dropped {
                tracing::error!(
                    "The {} listener panicked as it was dropped, the others go on: {}",
                    entry.name(),
                    panic_text(panic.as_ref())
                );
            }
        }
    }
}

impl Inner {
    fn ctx<'a>(&'a self, cause: &'a Cause, web: Option<&'a crate::http::WebContext>) -> Ctx<'a> {
        Ctx {
            factory: &self.factory,
            conf: self.factory.conf_snapshot(),
            draining: &self.draining,
            boot: &self.boot,
            web,
            cause,
        }
    }

    /// The web listeners' context, while it is installed.
    fn web(&self) -> Option<Arc<crate::http::WebContext>> {
        lock(&self.web).clone()
    }

    /// One pass over `entries` (the lock held by the caller) for `causes`, the first of which the entries read; `boot`
    /// for a staged boot pass ([`Registry::run`]), never for the worker's.
    fn pass(
        &self,
        entries: &mut [Box<dyn Entry>],
        scope: Scope,
        causes: &[Cause],
        end_now: &[String],
        boot: bool,
    ) -> Result<Vec<Outcome>, Error> {
        debug_assert!(!ExecutionContext::is_entered(), "{PLAIN_THREAD}");
        let Some(cause) = causes.first() else {
            return Ok(Vec::new());
        };
        let pass = Pass {
            boot,
            may_start: !self.shutting_down.load(Ordering::SeqCst),
            end_now,
            asked: causes.iter().any(|cause| matches!(cause, Cause::Request { .. })),
            cause: cause_text(causes),
        };
        let web = self.web();
        let ctx = self.ctx(cause, web.as_deref());
        if !boot {
            // a setting set while running, or one a reload changed, is the conf's from now on for a server started on
            // an address (`crate::http::AddressHold`)
            web::release_held(&ctx, causes);
        }
        let mut outcomes = Vec::new();
        let mut fatal = None;
        let mut started = Vec::new();
        let mut stopping: Vec<Stopping> = Vec::new();
        // an entry that let go of what it held (in either order with one that failed on it, since stops finish only
        // at the pass's end): one more pass at once if an entry is left failing, never for a boot pass (its stages start
        // what nothing held) nor for a pass asked only as a follow-up, so two entries that take a port from each other
        // ask for one pass each time, never a loop; a follow-up merged with another request may ask, as that request
        let may_follow_up = !boot && !causes.iter().all(|cause| *cause == Cause::Signal(FOLLOW_UP));
        let mut let_go = false;
        for (index, entry) in entries.iter_mut().enumerate() {
            if !scope.covers(entry.stage()) {
                continue;
            }
            let name = entry.name();
            if !boot && !entry.booted() {
                // a request during the boot: its stage has not run, so it neither starts nor waits for a restart
                outcomes.push(Outcome {
                    name: name.to_string(),
                    action: Action::Same,
                    detail: "waits for its boot stage".to_string(),
                });
                continue;
            }
            let acts = boot || entry.live();
            // the slot catches a panic in each call into its listener; this is the last guard, for the rest of it
            let acted = catch_unwind(AssertUnwindSafe(|| {
                if acts {
                    entry.reconcile(&ctx, &pass, &mut stopping)
                } else {
                    entry.hold(&ctx)
                }
            }));
            let outcome = match acted {
                Ok(outcome) => outcome,
                Err(panic) => {
                    let detail = format!("the registry's handling of it panicked: {}", panic_text(panic.as_ref()));
                    tracing::error!("The {name} listener failed, the others go on: {detail}");
                    // what ran may have gone with the panic: the row, and those it owns, say so rather than on
                    if !entry.is_running() {
                        moqui_core::startup::listener(&self.factory, name, State::Failed(detail.clone()));
                        moqui_core::startup::set_cause(&self.factory, Section::Listener, name, pass.cause.as_str());
                        for extra in entry.extra_rows() {
                            moqui_core::startup::listener(
                                &self.factory,
                                *extra,
                                State::off(format!("{name} is not running")),
                            );
                            moqui_core::startup::set_cause(
                                &self.factory,
                                Section::Listener,
                                extra,
                                pass.cause.as_str(),
                            );
                        }
                    }
                    Outcome {
                        name: name.to_string(),
                        action: Action::Failed,
                        detail,
                    }
                }
            };
            if boot && entry.fatal_at_boot() && outcome.action == Action::Failed {
                fatal = Some(
                    entry
                        .take_boot_error()
                        .unwrap_or_else(|| Error::new(outcome.detail.clone())),
                );
            } else if outcome.action == Action::Started {
                started.push(index);
            }
            self.publish(index, entry.as_ref(), &ctx);
            let_go |= may_follow_up && acts && lets_go(outcome.action);
            outcomes.push(outcome);
            if fatal.is_some() {
                // the boot stops here, as its `?` did before the registry: no later entry of the stage starts
                break;
            }
        }
        // every stop of the pass has begun, so their graces run together rather than one after another
        for stop in stopping {
            stop.finish();
        }
        // what depends on each listener may have started or stopped later in the pass (SIP after call media), which the
        // services' dependents guard reads from the rows (plans/archive/Runtime-Config.md §3.6)
        self.refresh_dependents(entries, &ctx);
        let Some(err) = fatal else {
            // decided once the pass is over, every stop of it finished, so what they held is let go; only set here, and
            // taken by `after_pass`, so a pass between this one and its `after_pass` neither hides nor takes it
            if let_go && self.any_failing() {
                self.follow_up.store(true, Ordering::SeqCst);
            }
            return Ok(outcomes);
        };
        // what this pass started stops again before the boot's error goes back (HTTP when HTTPS then failed)
        let deadline = deadline_after(FAILED_BOOT_WAIT);
        for &index in started.iter().rev() {
            entries[index].begin_stop(StopHow::Process);
        }
        for &index in started.iter().rev() {
            let entry = &mut entries[index];
            let finished = catch_unwind(AssertUnwindSafe(|| entry.finish_stop(&ctx, &pass, deadline)));
            if let Err(panic) = finished {
                tracing::error!(
                    "The {} listener's stop failed, the others go on: {}",
                    entry.name(),
                    panic_text(panic.as_ref())
                );
            }
            self.publish(index, entry.as_ref(), &ctx);
        }
        Err(err)
    }

    /// Whether an entry, as last published, is failing: live and Failed, Skipped, or running with a last error (a part
    /// of its bind that did not open, a new bind it could not take).
    fn any_failing(&self) -> bool {
        lock(&self.published).iter().any(|published| failing(&published.info))
    }

    /// Each entry's published dependents as they are now.
    fn refresh_dependents(&self, entries: &[Box<dyn Entry>], ctx: &Ctx) {
        let now: Vec<Vec<String>> = entries.iter().map(|entry| entry.dependents(ctx)).collect();
        let mut published = lock(&self.published);
        for (slot, dependents) in published.iter_mut().zip(now) {
            slot.info.dependents = dependents;
        }
    }

    fn publish(&self, index: usize, entry: &dyn Entry, ctx: &Ctx) {
        entry.tell(ctx);
        let published = Published {
            info: entry.info(ctx),
            address: entry.address(),
        };
        self.factory
            .extension(|_| Addresses::default())
            .set(entry.name(), published.address, entry.tcp_addresses());
        if let Some(slot) = lock(&self.published).get_mut(index) {
            *slot = published;
        }
    }
}

/// Whether a listener as published is failing: live and Failed or busy, or kept on its old settings because the new ones
/// did not bind, or running with part of its bind (`last_error` while it runs).
fn failing(info: &ListenerInfo) -> bool {
    info.live && (matches!(info.state, State::Failed(_) | State::Skipped(_)) || info.last_error.is_some())
}

/// Whether an entry's action let go of what it held: it stopped, or bound again (the old bind's stop lets go of what the
/// new one does not take over, a port the edge tunnels leave to XMPP).
fn lets_go(action: Action) -> bool {
    matches!(action, Action::Stopped | Action::Rebound)
}

/// After a pass: the one more pass it asked for at once ([`follow_up`]), else the retry while a listener fails. The
/// follow-up's own end asks for the retry if it still does.
fn after_pass(inner: &Arc<Inner>) {
    if !follow_up(inner) {
        retry_if_failing(inner);
    }
}

/// Ask for the pass the last one asked for at once (plans/archive/Runtime-Config.md RC11-c): an entry of it let go of what it held
/// and it left an entry failing, which may take now what it could not, rather than at the 30-second retry (an
/// all-in-one node's XMPP port the edge tunnels held until their turn in the same pass, or the tunnels' port XMPP let go
/// as it was turned off). Merged with what else waits, as any request; not while the registry stops, and the worker drops
/// it once the process stop has begun ([`worker::join`]). Whether it was asked.
fn follow_up(inner: &Arc<Inner>) -> bool {
    if !inner.follow_up.swap(false, Ordering::SeqCst) || inner.shutting_down.load(Ordering::SeqCst) {
        return false;
    }
    // nobody waits for the answer: the pass records each row
    drop(worker::submit(
        inner,
        ReconcileRequest::new(Cause::Signal(FOLLOW_UP)),
        Duration::ZERO,
    ));
    true
}

/// Ask for a pass after [`RETRY_EVERY`] while a live listener is Failed, was Skipped for a busy port or was kept on its
/// old settings, unless one is waiting already: the port may have been let go since.
fn retry_if_failing(inner: &Arc<Inner>) {
    if inner.any_failing()
        && !inner.shutting_down.load(Ordering::SeqCst)
        && !inner.retrying.swap(true, Ordering::SeqCst)
    {
        // nobody waits for the answer: the pass records each row
        drop(worker::submit(
            inner,
            ReconcileRequest::new(Cause::Signal(RETRY)),
            RETRY_EVERY,
        ));
    }
}

/// How long a boot pass that failed waits for what it started to stop: nothing has taken a connection yet.
const FAILED_BOOT_WAIT: Duration = Duration::from_secs(5);

/// What a pass or stop asserts of its thread (plans/archive/Runtime-Config.md §8.1).
const PLAIN_THREAD: &str =
    "a listener pass or stop runs on a plain thread, and this one has an ExecutionContext entered";

/// `wait` from now, or as far as an instant goes for a wait too long to add.
fn deadline_after(wait: Duration) -> Instant {
    let now = Instant::now();
    now.checked_add(wait)
        .or_else(|| now.checked_add(Duration::from_secs(60 * 60 * 24 * 365)))
        .unwrap_or(now)
}

/// The causes of a merged pass as one text, each named once, in the order they came.
fn cause_text(causes: &[Cause]) -> String {
    let mut texts: Vec<String> = Vec::new();
    for cause in causes {
        let text = cause.to_string();
        if !texts.contains(&text) {
            texts.push(text);
        }
    }
    texts.join("; ")
}

fn panic_text(panic: &(dyn std::any::Any + Send)) -> String {
    panic
        .downcast_ref::<&str>()
        .map(ToString::to_string)
        .or_else(|| panic.downcast_ref::<String>().cloned())
        .unwrap_or_else(|| "no message".to_string())
}

#[cfg(test)]
mod tests;
