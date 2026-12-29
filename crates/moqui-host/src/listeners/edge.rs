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

//! The edge node's conf tunnel ports' entry, "Edge tunnels" (plans/archive/Runtime-Config.md §3.2, RC8), live, on a node that
//! takes edge links: `edge@ssh-tunnel-port` (on `edge@ssh-tunnel-host`), `edge@xmpp-port` and `edge@xmpp-tls-port` (on
//! `edge@xmpp-host`) are each a port of their own, open while set (by each port, as before: empty is off), and opened,
//! closed and moved while the server runs. Each port is a bind with its own stop ([`PortRun`]): a new start takes over
//! the ports whose kind and address did not change, so turning one port on or off, or moving it, leaves the others'
//! connections alone; a port stopped takes no new connection and lets its port go at once, and its connections end
//! after the grace, or at once with "end connections now". A port moved onto an address an old one holds stops only the
//! old ports it does not take over first ([`Listener::stop_for`]).
//!
//! Each port opens on its own (AGENTS.md, failure tolerance): one that does not bind is logged and named on the row, the
//! others open, and the start fails only when none does. The registry keeps what did not open as the entry's last
//! error ([`Running::incomplete`]), and its retry starts the entry again with the same ports, which takes over those
//! that run and tries only the missing ones. A port that is not one, a host that is not an IP address, or a port another
//! of the set takes already, leaves that port off, named on the row; on an all-in-one node a port that is the server's
//! own XMPP port is not listened on, as that port takes the paired nodes' domains itself. The ports of one pairing each
//! (`EdgePort` rows, `edge_link::tunnel::watch_rows`) are not the registry's. The ports that run are what the edge
//! node's offer names (`edge_link::tunnel::conf_port`).

use std::net::SocketAddr;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex, OnceLock, Weak};
use std::time::{Duration, Instant};

use moqui_core::listeners::Cause;
use moqui_core::startup::State;
use moqui_lib::error::Error;
use moqui_lib::source_guard::SourceSlots;
use moqui_lib::sync::lock;
use tokio::sync::watch;

use super::{Ctx, EndNow, Listener, Now, Running, Stage, StopHow, StopPhase, Wanted};
use crate::edge_link::tunnel::{self, ConfTunnels, PortRoute, PortStop, TunnelPort};
use crate::edge_link::{TUNNEL_LISTENER, TUNNEL_PORTS, TUNNEL_SSH};
use crate::held::Held;
use crate::port_check::{Proto, Target};

/// The startup report's name.
const NAME: &str = TUNNEL_LISTENER;

/// The settings the entry reads: each port and its host.
const SELECTORS: [&str; 5] = [
    "edge@ssh-tunnel-port",
    "edge@ssh-tunnel-host",
    "edge@xmpp-port",
    "edge@xmpp-tls-port",
    "edge@xmpp-host",
];

/// Its row while no port is set.
const NONE_SET: &str = "edge@ssh-tunnel-port, edge@xmpp-port and edge@xmpp-tls-port are not set";

/// The ports to open, each set one's tunnel kind and address, in the order of [`TUNNEL_PORTS`].
pub(crate) type TunnelBinds = Vec<(&'static str, SocketAddr)>;

/// What the conf tunnel ports want of the running conf `setting` reads (by selector, trimmed): each port that is set
/// and is one, on its host; one that is not, or whose host is not an IP address, is left out and named in the notes,
/// as is one that collides with a port before it in the set (`xmpp-port` the same as `xmpp-tls-port`, say), and one
/// that `own_port` says is the server's own XMPP port (an all-in-one node's, which takes the paired nodes' domains
/// itself). Off while none is left, naming why.
pub(super) fn tunnels_wanted(
    setting: &dyn Fn(&str) -> String,
    own_port: &dyn Fn(SocketAddr) -> Option<&'static str>,
) -> Wanted<TunnelBinds, Vec<String>> {
    let mut binds: TunnelBinds = Vec::new();
    let mut names: Vec<&str> = Vec::new();
    let mut notes = Vec::new();
    for (kind, port_name, host_name, what) in TUNNEL_PORTS {
        let address = match crate::edge_link::tunnel_address_of(setting, port_name, host_name, what) {
            None => continue,
            Some(Err(reason)) => {
                notes.push(reason);
                continue;
            }
            Some(Ok(address)) => address,
        };
        let taken = binds
            .iter()
            .zip(&names)
            .find(|((_, held), _)| collide(*held, address))
            .map(|(_, name)| *name);
        if let Some(earlier) = taken {
            notes.push(format!("{port_name} {address} is {earlier}'s port too; {what} is off"));
            continue;
        }
        match own_port(address) {
            Some(own) => notes.push(format!(
                "{port_name} {address} is the server's own XMPP port ({own}), which takes the paired nodes' XMPP domains \
                 too"
            )),
            None => {
                binds.push((kind, address));
                names.push(port_name);
            }
        }
    }
    if binds.is_empty() {
        return Wanted::Off(if notes.is_empty() {
            NONE_SET.to_string()
        } else {
            notes.join("; ")
        });
    }
    Wanted::On {
        bind: binds,
        in_place: notes,
    }
}

/// The port target of a tunnel port of `kind` on `bind`, for a failed bind's explanation.
fn target_of(kind: &str, bind: SocketAddr) -> Target {
    let property = TUNNEL_PORTS
        .iter()
        .find(|(of, ..)| *of == kind)
        .map_or("edge", |(_, port_name, ..)| *port_name);
    Target::optional(NAME, property, bind.ip(), bind.port(), Proto::Tcp)
}

/// Whether two tunnel addresses would collide while both are bound: the same port, not one of the kernel's choosing,
/// on the same address or with either on every address.
fn collide(old: SocketAddr, new: SocketAddr) -> bool {
    old.port() == new.port()
        && old.port() != 0
        && (old.ip() == new.ip() || old.ip().is_unspecified() || new.ip().is_unspecified())
}

/// Whether binding `new` would collide with `old` while it is bound: a port of `new` that a start does not take over
/// from `old` (the same kind on the same address) collides with one of `old`'s. The old ports then stop first.
pub(super) fn tunnels_overlap(old: &TunnelBinds, new: &TunnelBinds) -> bool {
    new.iter()
        .filter(|port| !old.contains(port))
        .any(|(_, address)| old.iter().any(|(_, held)| collide(*held, *address)))
}

/// The row of the ports that run, and the notes on those that do not: left off by the conf, or that did not open.
fn state_of(ports: &[Arc<PortRun>], notes: &[String], failed: &[String]) -> State {
    let mut text = ports
        .iter()
        .map(|port| format!("{} tcp {}", port.kind, port.address))
        .collect::<Vec<_>>()
        .join(", ");
    for note in notes.iter().chain(failed) {
        text = format!("{text}; {note}");
    }
    State::On(text)
}

/// One conf tunnel port while it runs: its accept loop and its connections, which stop on their own signals.
pub(crate) struct PortRun {
    kind: &'static str,
    /// The address asked for, by which a later start takes it over.
    bind: SocketAddr,
    /// The address it is bound to.
    address: SocketAddr,
    /// Turns true when it takes no more connections: its loop ends and lets its port go.
    accept: watch::Sender<bool>,
    /// Turns true when its connections end.
    connections: watch::Sender<bool>,
    held: Arc<Held>,
    /// Its stop has begun: no later start takes it over.
    stopping: AtomicBool,
    /// The runtime its loop runs on, where the grace waits.
    handle: tokio::runtime::Handle,
}

impl PortRun {
    /// Stop taking connections now, and end the connections after `grace`, or at once with none.
    fn begin_stop(&self, grace: Option<Duration>) {
        self.stopping.store(true, Ordering::SeqCst);
        self.accept.send_replace(true);
        let Some(grace) = grace else {
            self.connections.send_replace(true);
            return;
        };
        let connections = self.connections.clone();
        self.handle.spawn(async move {
            let mut ended = connections.subscribe();
            tokio::select! {
                () = tokio::time::sleep(grace) => {}
                _ = ended.wait_for(|ended| *ended) => {}
            }
            connections.send_replace(true);
        });
    }
}

/// The last holder of a port gone, it stops at once (a start that failed after it opened, the registry's close).
impl Drop for PortRun {
    fn drop(&mut self) {
        self.accept.send_replace(true);
        self.connections.send_replace(true);
    }
}

/// The conf tunnel ports as the registry holds them: the ports this start opened or took over.
pub(crate) struct TunnelsRun {
    ports: Vec<Arc<PortRun>>,
    /// The conf's notes on the ports it leaves off.
    notes: Vec<String>,
    /// The ports of its bind that did not open, each with why.
    failed: Vec<String>,
    /// The ports its stop stopped: those no newer start took over.
    stopped: Vec<Arc<PortRun>>,
}

impl TunnelsRun {
    /// Stop each port not kept: with `next` (a rebind's overlapping bind), those `next` does not name, which its start
    /// cannot take over; with none, those no newer run holds too.
    fn stop_ports(&mut self, grace: Option<Duration>, next: Option<&TunnelBinds>) {
        for port in &self.ports {
            let kept = match next {
                Some(next) => next.contains(&(port.kind, port.bind)),
                None => Arc::strong_count(port) > 1,
            };
            if !kept {
                port.begin_stop(grace);
                self.stopped.push(Arc::clone(port));
            }
        }
    }

    /// Wait up to `wait` in all until `done` holds of each port it stopped; false when one did not by then.
    fn wait_for(&self, wait: Duration, done: impl Fn(&Held, Duration) -> bool) -> bool {
        let deadline = Instant::now().checked_add(wait);
        self.stopped.iter().all(|port| {
            let left = deadline.map_or(wait, |deadline| deadline.saturating_duration_since(Instant::now()));
            done(&port.held, left)
        })
    }
}

impl Running<Vec<String>> for TunnelsRun {
    fn state(&self) -> State {
        state_of(&self.ports, &self.notes, &self.failed)
    }

    fn address(&self) -> Option<SocketAddr> {
        self.ports.first().map(|port| port.address)
    }

    fn tcp_addresses(&self) -> Vec<SocketAddr> {
        self.ports.iter().map(|port| port.address).collect()
    }

    /// The notes on the ports left off change with no port of its own changing.
    fn apply(&mut self, notes: &Vec<String>) {
        self.notes.clone_from(notes);
    }

    /// Stop the ports no newer start took over (one holds them too while it runs); those it took over go on.
    fn begin_stop(&mut self, how: StopHow) {
        self.stop_ports(super::grace_of(how), None);
    }

    fn end_now(&self) -> Option<EndNow> {
        let ending: Vec<watch::Sender<bool>> = self.stopped.iter().map(|port| port.connections.clone()).collect();
        Some(Arc::new(move || {
            for connections in &ending {
                connections.send_replace(true);
            }
        }))
    }

    fn released(&mut self, wait: Duration) -> bool {
        self.wait_for(wait, Held::released)
    }

    fn finished(&mut self, wait: Duration) -> bool {
        self.wait_for(wait, Held::finished)
    }

    fn connections(&self) -> Option<usize> {
        Some(self.ports.iter().map(|port| port.held.connections()).sum())
    }

    fn incomplete(&self) -> Option<String> {
        (!self.failed.is_empty()).then(|| self.failed.join("; "))
    }
}

/// The edge node's conf tunnel ports.
#[derive(Default)]
pub(crate) struct EdgeTunnels {
    /// The ports the last start opened or took over, which the next start takes over while their address is the same.
    current: Mutex<Vec<Weak<PortRun>>>,
    /// The XMPP ports' connections at once, the two together, for as long as the server runs.
    xmpp_slots: OnceLock<SourceSlots>,
    /// Why each kind's port last did not open, so a retry that fails the same way logs nothing new.
    failing: Mutex<Vec<(&'static str, String)>>,
}

impl EdgeTunnels {
    /// Open a port of `kind` on `bind` on `handle`'s runtime: its own loop and stop, its connections counted.
    fn open(
        &self,
        tunnels: &ConfTunnels,
        handle: &tokio::runtime::Handle,
        kind: &'static str,
        bind: SocketAddr,
    ) -> Result<PortRun, Error> {
        let (route, slots) = if kind == TUNNEL_SSH {
            let most = tunnels.server.config().max_ssh_tunnels.max(1);
            (PortRoute::OnlyPairing, tunnel::port_slots(most))
        } else {
            let shared = self
                .xmpp_slots
                .get_or_init(|| tunnel::port_slots(tunnel::MAX_XMPP_TUNNELS));
            (PortRoute::ByDomain, shared.clone())
        };
        let target = target_of(kind, bind);
        // the loop is spawned on the web runtime from this plain thread
        let _entered = handle.enter();
        let listener = tunnel::bind_port(bind).map_err(|err| Error::new(crate::port_check::explain(&target, &err)))?;
        let (accept, accepting) = watch::channel(false);
        let (connections, ending) = watch::channel(false);
        let held = Arc::new(Held::default());
        let stop = PortStop {
            accept: accepting,
            connections: ending,
            held: Some(Arc::clone(&held)),
        };
        let port = TunnelPort {
            kind,
            bind,
            route,
            slots,
        };
        let address = tunnel::serve_port(
            &tunnels.server,
            listener,
            port,
            Arc::clone(&tunnels.guard),
            tunnels.factory.clone(),
            stop,
        );
        tracing::info!("The edge {kind} tunnel port {address} is open");
        Ok(PortRun {
            kind,
            bind,
            address,
            accept,
            connections,
            held,
            stopping: AtomicBool::new(false),
            handle: handle.clone(),
        })
    }
}

impl Listener for EdgeTunnels {
    type Bind = TunnelBinds;
    type InPlace = Vec<String>;
    type Run = TunnelsRun;

    fn name(&self) -> &'static str {
        NAME
    }

    /// The web stage, first in it: `http::listen` makes the edge link that takes its connections down before the stage
    /// runs, and a link the HTTPS listener takes is then told of the ports in its Hello.
    fn stage(&self) -> Stage {
        Stage::Web
    }

    /// With the web listeners, before the runtime its loops run on stops.
    fn stop_phase(&self) -> StopPhase {
        StopPhase::Web
    }

    fn live(&self) -> bool {
        true
    }

    fn selectors(&self) -> &'static [&'static str] {
        &SELECTORS
    }

    /// Not yet before the web listeners' context; off on a node that takes no links (no certificate to pair with, or
    /// no link key) and on one without the front set; a port busy at the start check skips them all at boot, as before
    /// the registry, and a later pass tries again.
    fn wanted(&self, ctx: &Ctx) -> Wanted<TunnelBinds, Vec<String>> {
        let Some(web) = ctx.web else {
            return Wanted::NotYet;
        };
        let Some(tunnels) = web.edge_tunnels() else {
            return Wanted::Off("this node takes no links".to_string());
        };
        // the TCP ports are the front set's (plans/archive/Edge-Node2.md §4.3): an edge node behind a front binds none
        if !tunnels.server.config().front {
            return Wanted::Off("instance@node-role edge has no ports: its front node takes them".to_string());
        }
        let setting = |selector: &str| {
            ctx.conf
                .value(selector)
                .map(|value| value.trim().to_string())
                .unwrap_or_default()
        };
        let all_in_one = moqui_core::edge::settings(ctx.factory).all_in_one();
        let own_port = |address: SocketAddr| {
            if all_in_one {
                tunnel::own_xmpp_clash(&setting, address)
            } else {
                None
            }
        };
        let wanted = tunnels_wanted(&setting, &own_port);
        if matches!(wanted, Wanted::On { .. }) && *ctx.cause == Cause::Boot {
            if let Some(busy) = crate::port_check::busy(NAME) {
                return Wanted::Skipped(busy);
            }
        }
        wanted
    }

    /// Take over each port whose kind and address did not change and open the rest, each on its own: one that does not
    /// bind is logged (when its reason is new) and named on the row, and the start fails only when no port runs.
    fn start(&self, ctx: &Ctx, binds: &TunnelBinds, notes: &Vec<String>) -> Result<Option<TunnelsRun>, Error> {
        let Some((web, tunnels)) = ctx.web.and_then(|web| web.edge_tunnels().map(|tunnels| (web, tunnels))) else {
            return Ok(None);
        };
        let current: Vec<Arc<PortRun>> = lock(&self.current)
            .iter()
            .filter_map(Weak::upgrade)
            .filter(|port| !port.stopping.load(Ordering::SeqCst))
            .collect();
        let mut ports = Vec::new();
        let mut failed = Vec::new();
        for (kind, bind) in binds {
            if let Some(port) = current.iter().find(|port| port.kind == *kind && port.bind == *bind) {
                ports.push(Arc::clone(port));
                continue;
            }
            match self.open(tunnels, web.handle(), kind, *bind) {
                Ok(port) => {
                    lock(&self.failing).retain(|(of, _)| of != kind);
                    ports.push(Arc::new(port));
                }
                Err(err) => {
                    let what = TUNNEL_PORTS
                        .iter()
                        .find(|(of, ..)| of == kind)
                        .map_or("a tunnel port", |(.., what)| *what);
                    let reason = format!("{what} did not open: {err}");
                    let mut failing = lock(&self.failing);
                    if !failing.iter().any(|(of, said)| of == kind && *said == reason) {
                        tracing::error!("The edge tunnel ports, the others go on: {reason}");
                        failing.retain(|(of, _)| of != kind);
                        failing.push((kind, reason.clone()));
                    }
                    failed.push(reason);
                }
            }
        }
        if ports.is_empty() {
            return Err(Error::new(failed.join("; ")));
        }
        *lock(&self.current) = ports.iter().map(Arc::downgrade).collect();
        let running = ports.iter().map(|port| (port.kind, port.address)).collect();
        tunnel::set_conf_ports(ctx.factory, running);
        Ok(Some(TunnelsRun {
            ports,
            notes: notes.clone(),
            failed,
            stopped: Vec::new(),
        }))
    }

    fn overlaps(&self, old: &TunnelBinds, new: &TunnelBinds) -> bool {
        tunnels_overlap(old, new)
    }

    /// Before ports that overlap the old ones bind: stop only the old ports `next` does not take over (the ones it
    /// collides with among them), so the others go on and the start takes them over.
    fn stop_for(&self, run: &mut TunnelsRun, how: StopHow, next: &TunnelBinds) {
        run.stop_ports(super::grace_of(how), Some(next));
    }

    /// The first port's, for a pending bind's name.
    fn target(&self, binds: &TunnelBinds) -> Option<Target> {
        let (kind, address) = binds.first()?;
        Some(target_of(kind, *address))
    }

    /// With nothing running the offer names no conf tunnel port.
    fn published(&self, ctx: &Ctx, now: Now<'_, Vec<String>>) {
        match now {
            Now::Running(_) => {}
            Now::Off(_) | Now::Failed | Now::NotYet => tunnel::set_conf_ports(ctx.factory, Vec::new()),
        }
    }
}

#[cfg(test)]
#[path = "edge_tests.rs"]
mod tests;
