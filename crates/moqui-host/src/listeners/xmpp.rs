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

//! The XMPP server's entry (plans/archive/Runtime-Config.md §3.1, §3.2, RC8), live: `xmpp-server@enabled` starts and stops it
//! while the server runs. What its node is started for ([`XmppBind`]: the domain, the rooms' and uploads' domains, the
//! client ports and their hosts) is fixed for the node's life, so a change of any stops the node and starts another,
//! new first where the ports allow it: the sessions of the old node end with it, and a new domain gives its users new
//! addresses. The rest of `xmpp-server` it reads (the resumption and FAST token times, TURN for XMPP, the routed stanza
//! limits, the SCRAM decoy key, the upload base and size) applies to the next session ([`XmppLive`]), each open session
//! keeping what it started with. The webroot webapp's `https-port`, the upload base's port while
//! `xmpp-server/upload@url` is empty, is read at each pass but is not its own setting.
//!
//! On with no domain it is a Failed row naming it (§3.2), as when no client port that is set is a port; a dedicated
//! edge node never runs it (its tunnel ports take the clients, plans/archive/Edge-Node.md §5.4). Each client port opens
//! on its own (AGENTS.md, failure tolerance): one that is not a port is left closed and named, one that does not bind is
//! named on the row and a later pass opens it on the same node ([`Running::incomplete`]); the start fails only when none
//! of the ports set opens, and the boot leaves it out only when every port set was busy at the start check. Its stop
//! takes no new connection, lets the client ports go at once and tells its sessions, over TCP, WebSocket and tunnels,
//! `system-shutdown` after the grace, or at once with "end connections now" and at the process stop; a TLS handshake,
//! an all-in-one node's domain sniff and a connection piped to a paired node end with them. It owns a runtime, so a run
//! is dropped only on a plain thread, as every registry pass and stop runs (§8.1).

use std::net::SocketAddr;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex, Weak};
use std::time::Duration;

use moqui_core::context::conf_env::switch_on;
use moqui_core::listeners::Cause;
use moqui_core::startup::State;
use moqui_lib::error::Error;
use moqui_lib::sync::lock;

use super::{Ctx, EndNow, Listener, Now, Running, Stage, StopHow, StopPhase, Wanted};
use crate::port_check::{Proto, Target};
use crate::xmpp::{XmppBind, XmppLive, XmppNode, CLIENT_PORTS};

/// The startup report's name, as [`moqui_core::listeners::SWITCHES`] has it.
const NAME: &str = crate::xmpp::LISTENER;

/// Its switch (plans/archive/Runtime-Config.md §3.2).
const ENABLED: &str = moqui_core::comms::XMPP_ENABLED;

/// The SCRAM decoy key, a secret read from the seal's store when it was generated there.
const DECOY_KEY: &str = "xmpp-server@scram-decoy-key";

/// Why a dedicated edge node runs none.
const EDGE_NODE: &str = "an edge node starts no XMPP server";

/// The settings the entry reads: what its node is started for (federation's too), then what applies to the next
/// session.
const SELECTORS: [&str; 29] = [
    ENABLED,
    moqui_core::comms::XMPP_DOMAIN,
    "xmpp-server@rooms-domain",
    "xmpp-server@upload-domain",
    "xmpp-server@port",
    "xmpp-server@host",
    "xmpp-server@tls-port",
    "xmpp-server@tls-host",
    "xmpp-server@resume-seconds",
    "xmpp-server@fast-token-days",
    "xmpp-server@turn-enabled",
    "xmpp-server@routed-rate",
    "xmpp-server@routed-burst",
    DECOY_KEY,
    "xmpp-server/upload@url",
    "xmpp-server/upload@max-bytes",
    crate::xmpp::s2s::ENABLED,
    crate::xmpp::s2s::PORT,
    crate::xmpp::s2s::DIALBACK_SECRET,
    crate::xmpp::s2s::SELECTORS[0],
    crate::xmpp::s2s::SELECTORS[1],
    crate::xmpp::s2s::SELECTORS[2],
    crate::xmpp::s2s::SELECTORS[3],
    crate::xmpp::s2s::SELECTORS[4],
    crate::xmpp::s2s::SELECTORS[5],
    crate::xmpp::s2s::SELECTORS[6],
    crate::xmpp::s2s::SELECTORS[7],
    crate::xmpp::s2s::SELECTORS[8],
    crate::xmpp::s2s::THROUGH_EDGE,
];

/// What the XMPP server wants of the running conf `setting` reads (by selector, trimmed, empty when unset), with its
/// SCRAM decoy key `decoy_key`: off while its switch is off and on a dedicated edge node (`edge_node`); Failed naming
/// what is missing or wrong while it is on but cannot run (no domain, a client port that is not one); else what its node
/// is started for and what it takes in place.
pub(super) fn xmpp_wanted(
    setting: &dyn Fn(&str) -> String,
    edge_node: bool,
    decoy_key: &str,
    dialback_secret: &str,
) -> Wanted<XmppBind, XmppLive> {
    if !switch_on(&setting(ENABLED)) {
        return Wanted::Off(format!("{ENABLED} is false"));
    }
    if edge_node {
        return Wanted::Off(EDGE_NODE.to_string());
    }
    match crate::xmpp::settings(setting, decoy_key, dialback_secret) {
        Ok((bind, in_place)) => Wanted::On { bind, in_place },
        Err(reason) => Wanted::Failed(reason),
    }
}

/// Whether a node for `new` would take a port a node for `old` holds while both run: one of its client ports on the
/// port of one of `old`'s, on the same host or with either on every address. The old node then stops first.
pub(super) fn xmpp_overlaps(old: &XmppBind, new: &XmppBind) -> bool {
    // the client ports and the s2s port
    let ports = |bind: &XmppBind| {
        let s2s = bind.s2s.as_ref().and_then(|s2s| s2s.listen.clone());
        bind.ports.iter().flatten().cloned().chain(s2s).collect::<Vec<_>>()
    };
    let (old, new) = (ports(old), ports(new));
    old.iter().any(|(old_host, old_port)| {
        new.iter()
            .any(|(new_host, new_port)| super::host_overlaps((old_host, *old_port), (new_host, *new_port)))
    })
}

/// Why the boot leaves the XMPP server out: every client port `bind` sets was among the ports `busy` at the start check.
/// While one is free it starts, the busy one named on its row and opened by a later pass.
pub(super) fn skipped_at_boot(bind: &XmppBind, busy: &[u16]) -> Option<String> {
    let set: Vec<u16> = bind.ports.iter().flatten().map(|(_, port)| *port).collect();
    if set.is_empty() || !set.iter().all(|port| busy.contains(port)) {
        return None;
    }
    let ports: Vec<String> = set.iter().map(ToString::to_string).collect();
    Some(match ports.as_slice() {
        [one] => format!("port {one} was busy at the start check"),
        _ => format!("ports {} were busy at the start check", ports.join(" and ")),
    })
}

/// The port target of the first client port `bind` sets, for a pending bind's name and the pre-check.
fn target_of(bind: &XmppBind) -> Option<Target> {
    CLIENT_PORTS
        .iter()
        .zip(&bind.ports)
        .find_map(|((port_name, _, _), port)| {
            let (host, port) = port.as_ref()?;
            Some(Target::optional(NAME, port_name, host, *port, Proto::Tcp))
        })
}

/// The row of a node that runs with `live`: its client ports that run and its domain, its s2s port while it runs, then
/// the settings that are not what they should be and the ports that did not open.
pub(super) fn state_of(
    addresses: [Option<SocketAddr>; 2],
    s2s: Option<SocketAddr>,
    domain: &str,
    live: &XmppLive,
    failed: &[String],
) -> State {
    let opened: Vec<String> = CLIENT_PORTS
        .iter()
        .zip(addresses)
        .filter_map(|((_, _, direct), address)| {
            let kind = if *direct { "direct TLS" } else { "STARTTLS" };
            address.map(|address| format!("tcp {address} {kind}"))
        })
        .chain(s2s.map(|address| format!("tcp {address} server to server")))
        .collect();
    let mut text = if opened.is_empty() {
        format!("for {domain}, no client port")
    } else {
        format!("{}, for {domain}", opened.join(", "))
    };
    for note in live.problems.iter().chain(failed) {
        text = format!("{text}; {note}");
    }
    State::On(text)
}

/// A start of the XMPP server, as the registry holds it: the node it made, or took over to open the client ports an
/// earlier start of the same settings could not.
pub(crate) struct XmppRun {
    node: Arc<XmppNode>,
    /// The client ports of its bind that did not open, each with why.
    failed: Vec<String>,
    /// Its stop stopped the node: no newer run held it.
    stopped: bool,
    state: State,
}

impl XmppRun {
    /// What its row names besides its ports: the ports that did not open and why federation did not start.
    fn notes(&self) -> Vec<String> {
        self.failed.iter().chain(self.node.notes()).cloned().collect()
    }
}

impl Running<XmppLive> for XmppRun {
    fn state(&self) -> State {
        self.state.clone()
    }

    /// The STARTTLS client port's, else the direct TLS one's.
    fn address(&self) -> Option<SocketAddr> {
        let [starttls, direct] = self.node.addresses();
        starttls.or(direct)
    }

    /// Its client ports' and its federation port's.
    fn tcp_addresses(&self) -> Vec<SocketAddr> {
        let clients = self.node.addresses().into_iter().flatten();
        clients.chain(self.node.s2s_address()).collect()
    }

    /// The next session reads the new settings; the sessions open keep theirs.
    fn apply(&mut self, live: &XmppLive) {
        for problem in &live.problems {
            tracing::error!("XMPP: {problem}");
        }
        self.node.apply(live);
        self.state = state_of(
            self.node.addresses(),
            self.node.s2s_address(),
            self.node.domain(),
            live,
            &self.notes(),
        );
    }

    /// Stop the node, unless a newer run took it over (it holds it too): that run goes on with it.
    fn begin_stop(&mut self, how: StopHow) {
        if Arc::strong_count(&self.node) > 1 {
            return;
        }
        self.stopped = true;
        self.node.begin_stop(super::grace_of(how));
    }

    fn end_now(&self) -> Option<EndNow> {
        self.stopped.then(|| self.node.end_now_handle())
    }

    fn released(&mut self, wait: Duration) -> bool {
        !self.stopped || self.node.released(wait)
    }

    fn finished(&mut self, wait: Duration) -> bool {
        !self.stopped || self.node.finished(wait)
    }

    fn connections(&self) -> Option<usize> {
        Some(self.node.sessions())
    }

    fn incomplete(&self) -> Option<String> {
        (!self.failed.is_empty()).then(|| self.failed.join("; "))
    }
}

/// The XMPP server. On a dedicated edge node its refusal is logged once each time its switch is turned on.
#[derive(Default)]
pub(crate) struct Xmpp {
    /// The node the last start made or took over, which a start for the same settings takes over to open the client
    /// ports it lacks.
    current: Mutex<Weak<XmppNode>>,
    /// Why each client port last did not open, so a retry that fails the same way logs nothing new; forgotten when XMPP
    /// is turned off, so turned on again it logs them again.
    failing: Mutex<Vec<String>>,
    edge_warned: AtomicBool,
}

impl Xmpp {
    pub(crate) fn new() -> Self {
        Self::default()
    }

    /// Log the client ports that did not open whose reason is new.
    fn log_failed(&self, failed: &[String]) {
        let mut failing = lock(&self.failing);
        for reason in failed {
            if !failing.contains(reason) {
                tracing::error!("XMPP: a client port did not open, the others go on: {reason}");
            }
        }
        *failing = failed.to_vec();
    }
}

impl Listener for Xmpp {
    type Bind = XmppBind;
    type InPlace = XmppLive;
    type Run = XmppRun;

    fn name(&self) -> &'static str {
        NAME
    }

    fn stage(&self) -> Stage {
        Stage::Comms
    }

    fn stop_phase(&self) -> StopPhase {
        StopPhase::BeforeFactory
    }

    /// First before the factory, as today.
    fn stop_rank(&self) -> u8 {
        0
    }

    fn live(&self) -> bool {
        true
    }

    fn selectors(&self) -> &'static [&'static str] {
        &SELECTORS
    }

    /// From the pass's reading of the running conf, the decoy key from the seal's store; a dedicated edge node's refusal
    /// is logged when the switch turns on, and a client port busy at the start check skips it at boot and is tried again
    /// by a later pass.
    fn wanted(&self, ctx: &Ctx) -> Wanted<XmppBind, XmppLive> {
        let setting = |selector: &str| {
            ctx.conf
                .value(selector)
                .map(|value| value.trim().to_string())
                .unwrap_or_default()
        };
        let configured = switch_on(&setting(ENABLED));
        let settings = moqui_core::edge::settings(ctx.factory);
        let edge_node = settings.edge_node();
        // logged when the switch turns on, not at each pass while it stays on (a retry asks every 30 s)
        if !self.edge_warned.swap(configured, Ordering::SeqCst) && configured && edge_node {
            tracing::warn!(
                "XMPP: xmpp-server@enabled is true on a dedicated edge node (instance@node-role {}), which starts no XMPP \
                 server: edge@xmpp-port and edge@xmpp-tls-port tunnel clients to the local node",
                settings.role.as_str()
            );
        }
        // the secrets only while they are wanted, by their handles: the conf's, else the seal's store, where they are
        // generated
        let secret = |handle: &str| match ctx.factory.secret(handle) {
            Ok(key) => key.map(|key| key.trim().to_string()).unwrap_or_default(),
            Err(err) => {
                tracing::warn!("XMPP: {handle} could not be read: {err}");
                String::new()
            }
        };
        let decoy_key = if configured && !edge_node {
            secret(DECOY_KEY)
        } else {
            String::new()
        };
        let federates = configured && !edge_node && switch_on(&setting(crate::xmpp::s2s::ENABLED));
        let dialback_secret = if federates {
            secret(crate::xmpp::s2s::DIALBACK_SECRET)
        } else {
            String::new()
        };
        let wanted = xmpp_wanted(&setting, edge_node, &decoy_key, &dialback_secret);
        match &wanted {
            Wanted::On { bind, .. } if *ctx.cause == Cause::Boot => {
                skipped_at_boot(bind, &crate::port_check::busy_ports(NAME)).map_or(wanted, Wanted::Skipped)
            }
            _ => wanted,
        }
    }

    /// Take over the node a start for the same settings made, to open the client ports it lacks, or start a new one;
    /// each port opens on its own, and a new node fails only when none of the ports set opens.
    fn start(&self, ctx: &Ctx, bind: &XmppBind, live: &XmppLive) -> Result<Option<XmppRun>, Error> {
        let taken = lock(&self.current).upgrade().filter(|node| node.takes_over(bind));
        let node = match taken {
            Some(node) => {
                node.apply(live);
                node
            }
            None => {
                for problem in &live.problems {
                    tracing::error!("XMPP: {problem}");
                }
                Arc::new(XmppNode::new(ctx.factory, bind, live)?)
            }
        };
        let failed = node.open_missing();
        self.log_failed(&failed);
        if bind.ports.iter().any(Option::is_some) && node.addresses().iter().all(Option::is_none) {
            // dropped here, on the pass's plain thread, with its runtime
            return Err(Error::new(failed.join("; ")));
        }
        *lock(&self.current) = Arc::downgrade(&node);
        node.publish(ctx.factory);
        let notes: Vec<String> = failed.iter().chain(node.notes()).cloned().collect();
        Ok(Some(XmppRun {
            state: state_of(node.addresses(), node.s2s_address(), node.domain(), live, &notes),
            node,
            failed,
            stopped: false,
        }))
    }

    fn overlaps(&self, old: &XmppBind, new: &XmppBind) -> bool {
        xmpp_overlaps(old, new)
    }

    fn target(&self, bind: &XmppBind) -> Option<Target> {
        target_of(bind)
    }

    /// While a node runs the routes, the tunnels and the edge offer reach it (its start put it there); with none running
    /// they find none. Off, it forgets why client ports did not open.
    fn published(&self, ctx: &Ctx, now: Now<'_, XmppLive>) {
        match now {
            Now::Running(_) => {}
            Now::Off(_) => {
                lock(&self.failing).clear();
                crate::xmpp::now_off(ctx.factory);
            }
            Now::Failed | Now::NotYet => crate::xmpp::now_off(ctx.factory),
        }
    }
}

#[cfg(test)]
#[path = "xmpp_tests.rs"]
mod tests;
