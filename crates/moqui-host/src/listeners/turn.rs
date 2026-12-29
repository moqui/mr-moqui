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

//! The embedded TURN server's entry (plans/archive/Runtime-Config.md §3.1, §3.2, §3.7, RC8), live and its own listener since
//! RC8, after call media in the entries' order: `media-server/turn-server@enabled` starts and stops it while the server
//! runs. It needs call media: its relay peer is the media node's media port, its defaults are the media node's
//! addresses, and its URLs reach browsers and XMPP clients (XEP-0215) only through the media node's row and advert, so
//! with call media not running it is a Failed row naming it (§3.2). What a server is started for ([`TurnBind`]: its
//! ports and host, the public host and relay range, the secret) starts a new server when it changes, new first where
//! no port collides (each server's state is its own), else the old stops first; the relay peers, the caps and this
//! host's own addresses apply to the running server ([`TurnLive`]).
//!
//! Each listener opens on its own (AGENTS.md, failure tolerance): one that is not a port is left closed and named, one
//! that does not bind is named on the row and a later pass opens it on the same server ([`Running::incomplete`]), whose
//! allocations go on; the start fails only when none opens, and the boot leaves it out only when every port it sets
//! was busy at the start check. Its stop takes its URLs out of the media node's registration and advert at once, keeps
//! its allocations through the grace, or none with "end connections now" and at the process stop, then closes its
//! listeners, connections and relays, which ends them.

use std::net::SocketAddr;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex, Weak};
use std::time::Duration;

use moqui_core::context::conf_env::switch_on;
use moqui_core::context::ExecutionContextFactory;
use moqui_core::listeners::Cause;
use moqui_core::startup::State;
use moqui_lib::error::Error;
use moqui_lib::sync::lock;

use super::{Ctx, EndNow, Listener, Now, Running, Stage, StopHow, StopPhase, Wanted};
use crate::port_check::{Proto, Target};
use crate::rtc::stop::GraceStop;
use crate::rtc::turn::{self, Bound, TurnBind, TurnLive, TurnNode, ENABLED, PORT, SECRET, TLS443_HOST, TLS_PORT};

/// The startup report's name, as [`moqui_core::listeners::SWITCHES`] has it.
const NAME: &str = crate::rtc::TURN_LISTENER;

/// How long TURN's stop may take past its grace ([`Listener::stop_margin`]).
const TURN_STOP_MARGIN: Duration = Duration::from_secs(4);

/// Why it does not run while call media does not (plans/archive/Runtime-Config.md §3.2).
pub(super) const MEDIA_OFF: &str =
    "call media is not running (media-server@enabled): TURN relays to call media and is advertised by it";

/// The settings the entry reads: what a server is started for, then what applies to it in place.
const SELECTORS: [&str; 11] = [
    ENABLED,
    PORT,
    TLS_PORT,
    TLS443_HOST,
    "media-server/turn-server@host",
    "media-server/turn-server@public-host",
    "media-server/turn-server@relay-ports",
    SECRET,
    "media-server/turn-server@max-allocations",
    "media-server/turn-server@max-kbps",
    "media-server/turn-server@allowed-peers",
];

/// What TURN wants of the running conf `setting` reads (by selector, trimmed, empty when unset), with call media bound
/// at and advertised at `media` while it runs: off while its switch is off and on a front node (`front_only`); Failed
/// while call media does not run, or naming what is wrong while it is on but cannot start; else what its server is
/// started for and what it takes in place.
pub(super) fn turn_wanted(
    setting: &dyn Fn(&str) -> String,
    media: Option<(SocketAddr, SocketAddr)>,
    front_only: bool,
) -> Wanted<TurnBind, TurnLive> {
    if !switch_on(&setting(ENABLED)) {
        return Wanted::Off(format!("{ENABLED} is false"));
    }
    if front_only {
        return Wanted::Off(moqui_core::edge::FRONT_ONLY.to_string());
    }
    let Some((bound, public)) = media else {
        return Wanted::Failed(MEDIA_OFF.to_string());
    };
    match turn::settings(setting, bound, public) {
        Ok(Some((bind, in_place))) => Wanted::On { bind, in_place },
        Ok(None) => Wanted::Off(format!("{ENABLED} is false")),
        Err(err) => Wanted::Failed(err),
    }
}

/// The host and port of each listener `bind` sets: UDP and TCP on the one port, TLS, TLS on 443.
fn ports_of(bind: &TurnBind) -> Vec<(String, u16)> {
    let host = bind.bind.to_string();
    let mut ports = Vec::new();
    if let Some(port) = bind.port {
        ports.push((host.clone(), port));
    }
    if let Some(port) = bind.tls_port {
        ports.push((host, port));
    }
    if let Some(ip) = bind.tls443 {
        ports.push((ip.to_string(), 443));
    }
    ports
}

/// Whether a server for `new` would take a port a server for `old` holds while both run: one of its ports on the port
/// of one of `old`'s, on the same host or with either on every address. The old server then stops first.
pub(super) fn turn_overlaps(old: &TurnBind, new: &TurnBind) -> bool {
    let (old, new) = (ports_of(old), ports_of(new));
    old.iter().any(|(old_host, old_port)| {
        new.iter()
            .any(|(new_host, new_port)| super::host_overlaps((old_host, *old_port), (new_host, *new_port)))
    })
}

/// Why the boot leaves TURN out: every listener `bind` sets was busy at the start check, as `busy` lists their ports
/// (the one port twice, for UDP and TCP). While one is free it starts, the busy one named on its row and opened by a
/// later pass.
pub(super) fn skipped_at_boot(bind: &TurnBind, busy: &[u16]) -> Option<String> {
    let set: Vec<u16> = ports_of(bind).into_iter().map(|(_, port)| port).collect();
    let mut needed = set.clone();
    needed.extend(bind.port);
    if set.is_empty() || set.contains(&0) || !super::all_busy(&needed, busy) {
        return None;
    }
    let ports: Vec<String> = set.iter().map(ToString::to_string).collect();
    Some(match ports.as_slice() {
        [one] => format!("port {one} was busy at the start check"),
        _ => format!("ports {} were busy at the start check", ports.join(" and ")),
    })
}

/// The row of a server with `bound` open for `bind` and `live` in place: its URLs, then the settings that are not what
/// they should be and the listeners that did not open.
pub(super) fn state_of(bind: &TurnBind, bound: &Bound, live: &TurnLive, failed: &[String]) -> State {
    let mut text = turn::urls(bind, bound).join(", ");
    for note in live.problems.iter().chain(failed) {
        text = format!("{text}; {note}");
    }
    State::On(text)
}

/// A start of TURN, as the registry holds it: the server it made, or took over to open the listeners an earlier start
/// of the same settings could not.
pub(crate) struct TurnRun {
    node: Arc<TurnNode>,
    bind: TurnBind,
    factory: Weak<ExecutionContextFactory>,
    /// The listeners of its bind that did not open, each with why.
    failed: Vec<String>,
    /// Its stop stopped the server: no newer run held it ([`TurnNode::runs`]).
    stopped: bool,
    stop: GraceStop,
    state: State,
}

impl Running<TurnLive> for TurnRun {
    fn state(&self) -> State {
        self.state.clone()
    }

    /// The UDP listener's, else the first stream listener's.
    fn address(&self) -> Option<SocketAddr> {
        let bound = self.node.bound();
        bound.udp.or(bound.tcp).or(bound.tls).or(bound.tls443)
    }

    fn tcp_addresses(&self) -> Vec<SocketAddr> {
        let bound = self.node.bound();
        [bound.tcp, bound.tls, bound.tls443].into_iter().flatten().collect()
    }

    /// New permissions and allocations take the new peers and caps; the allocations open keep going.
    fn apply(&mut self, live: &TurnLive) {
        for problem in &live.problems {
            tracing::error!("TURN: {problem}");
        }
        self.node.apply(live);
        self.state = state_of(&self.bind, &self.node.bound(), live, &self.failed);
    }

    /// Stop the server, unless a newer run took it over (it holds it too): that run goes on with it. Its URLs leave the
    /// media node's registration and advert now; its allocations go on through the grace.
    fn begin_stop(&mut self, how: StopHow) {
        if !self.stopped {
            if self.node.runs() > 1 {
                return;
            }
            self.stopped = true;
            if let Some(factory) = self.factory.upgrade() {
                crate::rtc::clear_turn(&factory, self.node.generation);
            }
        }
        let node = Arc::clone(&self.node);
        self.stop
            .begin("moqui-turn-stop", super::grace_of(how), move || node.shut());
    }

    fn end_now(&self) -> Option<EndNow> {
        self.stopped.then(|| self.stop.end_now_handle())
    }

    fn released(&mut self, wait: Duration) -> bool {
        !self.stopped || self.stop.finished(wait)
    }

    fn finished(&mut self, wait: Duration) -> bool {
        !self.stopped || self.stop.finished(wait)
    }

    fn incomplete(&self) -> Option<String> {
        (!self.failed.is_empty()).then(|| self.failed.join("; "))
    }
}

/// Dropped with no stop begun (the registry's close), it stops its server here, its URLs gone, unless a newer run holds
/// the server.
impl Drop for TurnRun {
    fn drop(&mut self) {
        let others = self.node.let_go();
        if self.stopped {
            let node = Arc::clone(&self.node);
            self.stop.end(move || node.shut());
        } else if others == 0 {
            if let Some(factory) = self.factory.upgrade() {
                crate::rtc::clear_turn(&factory, self.node.generation);
            }
            // here, not wherever its last `Arc` happens to drop (a revocation on the media driver's thread)
            self.node.shut();
        }
    }
}

/// The TURN server. On a front node its refusal is logged once each time its switch is turned on.
#[derive(Default)]
pub(crate) struct Turn {
    /// The server the last start made or took over, which a start for the same settings takes over to open the
    /// listeners it lacks.
    current: Mutex<Weak<TurnNode>>,
    /// Why each listener last did not open, so a retry that fails the same way logs nothing new; forgotten when TURN is
    /// turned off, so turned on again it logs them again.
    failing: Mutex<Vec<String>>,
    front_warned: AtomicBool,
}

impl Turn {
    pub(crate) fn new() -> Self {
        Self::default()
    }

    /// Log the listeners that did not open whose reason is new.
    fn log_failed(&self, failed: &[String]) {
        let mut failing = lock(&self.failing);
        for reason in failed {
            if !failing.contains(reason) {
                tracing::error!("TURN: a listener did not open, the others go on: {reason}");
            }
        }
        *failing = failed.to_vec();
    }
}

impl Listener for Turn {
    type Bind = TurnBind;
    type InPlace = TurnLive;
    type Run = TurnRun;

    fn name(&self) -> &'static str {
        NAME
    }

    fn stage(&self) -> Stage {
        Stage::Comms
    }

    fn stop_phase(&self) -> StopPhase {
        StopPhase::BeforeFactory
    }

    /// Last before the factory, after call media, as its server stopped at the end of the media node's stop before RC8.
    fn stop_rank(&self) -> u8 {
        3
    }

    fn live(&self) -> bool {
        true
    }

    fn selectors(&self) -> &'static [&'static str] {
        &SELECTORS
    }

    /// From the pass's reading of the running conf, the secret from the seal's store only while TURN can start, and
    /// call media as it runs after its own entry acted in this pass; a front node's refusal is logged when the switch
    /// turns on, and the ports all busy at the start check skip it at boot.
    fn wanted(&self, ctx: &Ctx) -> Wanted<TurnBind, TurnLive> {
        let conf = |selector: &str| {
            ctx.conf
                .value(selector)
                .map(|value| value.trim().to_string())
                .unwrap_or_default()
        };
        let configured = switch_on(&conf(ENABLED));
        let warn = !self.front_warned.swap(configured, Ordering::SeqCst) && configured;
        let front_only = moqui_core::edge::front_refuses(ctx.factory, ENABLED, warn);
        let media = crate::rtc::running(ctx.factory).map(|media| (media.bound, media.public));
        // the secret only while it is wanted, by its handle: the conf's, else the seal's store, where it is generated
        let secret = if configured && !front_only && media.is_some() {
            match ctx.factory.secret(SECRET) {
                Ok(secret) => secret.map(|secret| secret.trim().to_string()).unwrap_or_default(),
                Err(err) => {
                    tracing::warn!("TURN: {SECRET} could not be read: {err}");
                    String::new()
                }
            }
        } else {
            String::new()
        };
        let setting = |selector: &str| {
            if selector == SECRET {
                secret.clone()
            } else {
                conf(selector)
            }
        };
        let wanted = turn_wanted(&setting, media, front_only);
        match &wanted {
            Wanted::On { bind, .. } if *ctx.cause == Cause::Boot => {
                skipped_at_boot(bind, &crate::port_check::busy_ports(NAME)).map_or(wanted, Wanted::Skipped)
            }
            _ => wanted,
        }
    }

    /// Take over the server a start for the same settings made, to open the listeners it lacks, or start a new one;
    /// each listener opens on its own, and a new server fails only when none opens.
    fn start(&self, ctx: &Ctx, bind: &TurnBind, live: &TurnLive) -> Result<Option<TurnRun>, Error> {
        let taken = lock(&self.current).upgrade().filter(|node| node.takes_over(bind));
        let (node, failed) = match taken {
            Some(node) => {
                node.apply(live);
                let failed = node.open_missing();
                (node, failed)
            }
            None => {
                for problem in &live.problems {
                    tracing::error!("TURN: {problem}");
                }
                let (node, failed) = turn::start(ctx.factory.runtime_dir(), bind, live).map_err(Error::new)?;
                let node = Arc::new(node);
                if bind.pairings {
                    node.follow_pairings(ctx.factory);
                }
                (node, failed)
            }
        };
        self.log_failed(&failed);
        *lock(&self.current) = Arc::downgrade(&node);
        node.hold();
        let bound = node.bound();
        crate::rtc::set_turn(ctx.factory, &node, turn::urls(bind, &bound));
        Ok(Some(TurnRun {
            state: state_of(bind, &bound, live, &failed),
            node,
            bind: bind.clone(),
            factory: Arc::downgrade(ctx.factory),
            failed,
            stopped: false,
            stop: GraceStop::default(),
        }))
    }

    /// It relays to call media: "end connections now" asked of call media ends its allocations at once too.
    fn depends_on(&self) -> &'static [&'static str] {
        &[crate::rtc::LISTENER]
    }

    /// Its server's stop: its thread, and its listeners' tasks, waited for up to 2 s.
    fn stop_margin(&self) -> Duration {
        TURN_STOP_MARGIN
    }

    fn overlaps(&self, old: &TurnBind, new: &TurnBind) -> bool {
        turn_overlaps(old, new)
    }

    fn target(&self, bind: &TurnBind) -> Option<Target> {
        match (bind.port, bind.tls_port, bind.tls443) {
            (Some(port), _, _) => Some(Target::optional(NAME, PORT, bind.bind, port, Proto::Udp)),
            (None, Some(port), _) => Some(Target::optional(NAME, TLS_PORT, bind.bind, port, Proto::Tcp)),
            (None, None, Some(ip)) => Some(Target::optional(NAME, TLS443_HOST, ip, 443, Proto::Tcp)),
            (None, None, None) => None,
        }
    }

    /// After each pass, right after call media's entry: the media node is told TURN's URLs as they are now, the first
    /// time and whenever they changed, so it registers and advertises them. Off, it forgets why listeners did not open.
    fn published(&self, ctx: &Ctx, now: Now<'_, TurnLive>) {
        if matches!(now, Now::Off(_)) {
            lock(&self.failing).clear();
        }
        crate::rtc::turn_changed(ctx.factory);
    }
}

#[cfg(test)]
#[path = "turn_tests.rs"]
mod tests;
