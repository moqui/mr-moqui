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

//! Call media's entry (plans/archive/Runtime-Config.md §3.1, §3.2, RC8), live: `media-server@enabled` starts and stops it while
//! the server runs, and a change of its port, host, ICE-TCP port or public address starts it again ([`MediaConfig`]); it
//! has nothing in place. Its driver's command channel is the process's one, so a new start never runs beside the old:
//! every change stops the old node first ([`Listener::overlaps`] is always true), which ends its calls. An ICE-TCP port
//! that did not bind is named on the row and is [`Running::incomplete`], so the registry's retry starts it again with the
//! same settings, which takes the running node over and opens only that port (RC11-c), its calls going on.
//!
//! On but missing what it needs (a port that is not one, every address bound with no public address) it is a Failed
//! row naming it (§3.2); a front node never runs it (plans/archive/Edge-Node2.md §4.7), and its media port busy at the start
//! check skips it at boot. Its stop takes no new call (the node registers draining), keeps the calls on it through the
//! grace, or none with "end connections now" and at the process stop, then lets its ports go, removes its row and ends
//! its calls as a lost media node's, so their participants are told the call ended (`rtc::MediaNode`). The SIP engine
//! depends on it ([`Listener::dependents`]): turned off, the engine fails in the same pass, after call media in the
//! entries' order, and turned on, it starts in the same pass.

use std::net::SocketAddr;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::Mutex;
use std::time::Duration;

use moqui_core::context::conf_env::switch_on;
use moqui_core::listeners::Cause;
use moqui_core::startup::State;
use moqui_lib::error::Error;
use moqui_lib::sync::lock;

use super::{Ctx, EndNow, Listener, Running, Stage, StopHow, StopPhase, Wanted};
use crate::port_check::{Proto, Target};
use crate::rtc::{MediaConfig, MediaNode};

/// The startup report's name, as [`moqui_core::listeners::SWITCHES`] has it.
const NAME: &str = crate::rtc::LISTENER;

/// Its switch and port (plans/archive/Runtime-Config.md §3.2).
const ENABLED: &str = "media-server@enabled";
const PORT: &str = "media-server@port";

/// The settings the entry reads, each of which starts it again.
const SELECTORS: [&str; 5] = [
    ENABLED,
    PORT,
    "media-server@host",
    "media-server@tcp-port",
    "media-server@public-address",
];

/// How long call media's stop may take past its grace ([`Listener::stop_margin`]).
const MEDIA_STOP_MARGIN: Duration = Duration::from_secs(10);

/// What depends on call media while it runs: the SIP engine.
pub(super) const SIP_DEPENDS: &str = "SIP: phone calls need call media";

/// What call media wants of the running conf `setting` reads (by selector, trimmed, empty when unset): off while its
/// switch is off and on a front node (`front_only`); Failed naming what is wrong while it is on but cannot run; else the
/// bind it starts with.
pub(super) fn media_wanted(setting: &dyn Fn(&str) -> String, front_only: bool) -> Wanted<MediaConfig, ()> {
    if !switch_on(&setting(ENABLED)) {
        return Wanted::Off(format!("{ENABLED} is false"));
    }
    if front_only {
        return Wanted::Off(moqui_core::edge::FRONT_ONLY.to_string());
    }
    match crate::rtc::media_config_from(setting) {
        Ok(Some(config)) if config.public.ip().is_unspecified() => Wanted::Failed(format!(
            "media-server@host {} binds every address; set media-server@public-address to the one browsers reach",
            config.bind
        )),
        Ok(Some(config)) => Wanted::On {
            bind: config,
            in_place: (),
        },
        Ok(None) => Wanted::Off(format!("{ENABLED} is false")),
        Err(err) => Wanted::Failed(err),
    }
}

/// Why the boot leaves call media out: its media port was busy at the start check (an ICE-TCP port busy alone leaves
/// the media to start, ICE-TCP named on its row and opened by the retry).
pub(super) fn skipped_at_boot(config: &MediaConfig, busy: &[u16]) -> Option<String> {
    let port = config.bind.port();
    (port != 0 && busy.contains(&port)).then(|| format!("port {port} was busy at the start check"))
}

/// The row of a node bound at `bound`, advertised at `public`, with ICE-TCP at `tcp` or why it did not open.
pub(super) fn state_of(
    bound: SocketAddr,
    public: SocketAddr,
    tcp: Option<SocketAddr>,
    tcp_failed: Option<&str>,
) -> State {
    let tcp = tcp.map(|tcp| format!(", ICE-TCP tcp {tcp}")).unwrap_or_default();
    let failed = tcp_failed
        .map(|failed| format!("; {failed}, which the retry opens"))
        .unwrap_or_default();
    State::On(format!("udp {bound}{tcp}, advertised as {public}{failed}"))
}

/// A start of call media, as the registry holds it: the node it started, or took over to open its ICE-TCP port
/// ([`MediaNode`], whose runs are counted on the node as TURN's are on its server). Its stop stops the node only while no
/// newer run holds it; one that left it to a newer run (the registry's refill) stopped nothing, so it has nothing to end
/// now and has finished at once, and dropped it lets the node go to that run.
pub(crate) struct MediaRun {
    node: MediaNode,
    state: State,
}

impl Running<()> for MediaRun {
    fn state(&self) -> State {
        self.state.clone()
    }

    fn address(&self) -> Option<SocketAddr> {
        Some(self.node.bound)
    }

    /// Call media is UDP alone.
    fn tcp_addresses(&self) -> Vec<SocketAddr> {
        Vec::new()
    }

    fn begin_stop(&mut self, how: StopHow) {
        self.node.begin_stop(super::grace_of(how));
    }

    fn end_now(&self) -> Option<EndNow> {
        self.node.end_now_handle()
    }

    /// Its port goes with its calls, after the grace: a new start waits for both, so the calls the old one ended are
    /// not taken for the new one's.
    fn released(&mut self, wait: Duration) -> bool {
        self.node.finished(wait)
    }

    fn finished(&mut self, wait: Duration) -> bool {
        self.node.finished(wait)
    }

    /// The ICE-TCP port that did not open: the registry keeps it as the last error, and its retry starts call media
    /// again with the same settings, which takes this node over and tries only that port.
    fn incomplete(&self) -> Option<String> {
        self.node.tcp_failed.clone()
    }
}

/// Call media. On a front node its refusal is logged once each time its switch is turned on.
#[derive(Default)]
pub(crate) struct CallMedia {
    front_warned: AtomicBool,
    /// Why ICE-TCP last did not open on the node that runs, so a retry that fails the same way logs nothing new.
    failing: Mutex<Option<String>>,
}

impl CallMedia {
    pub(crate) fn new() -> Self {
        Self::default()
    }

    /// Log why ICE-TCP did not open, when the reason is new or the node is (`fresh`: started after it was off, or for
    /// other settings); none forgets the last.
    fn log_failed(&self, failed: Option<&str>, fresh: bool) {
        let mut failing = lock(&self.failing);
        if fresh {
            *failing = None;
        }
        if let Some(reason) = failed.filter(|reason| failing.as_deref() != Some(*reason)) {
            tracing::error!("Call media: {reason}; the UDP media goes on, and the retry opens it");
        }
        *failing = failed.map(ToString::to_string);
    }
}

impl Listener for CallMedia {
    type Bind = MediaConfig;
    type InPlace = ();
    type Run = MediaRun;

    fn name(&self) -> &'static str {
        NAME
    }

    fn stage(&self) -> Stage {
        Stage::Comms
    }

    fn stop_phase(&self) -> StopPhase {
        StopPhase::BeforeFactory
    }

    /// Before the factory, after SIP (whose legs are in it), so its last acts (its row's removal, its calls' end) run
    /// while the services do.
    fn stop_rank(&self) -> u8 {
        2
    }

    fn live(&self) -> bool {
        true
    }

    fn selectors(&self) -> &'static [&'static str] {
        &SELECTORS
    }

    /// From the pass's reading of the running conf; a front node's refusal is logged when the switch turns on, and a
    /// media port busy at the start check skips it at boot.
    fn wanted(&self, ctx: &Ctx) -> Wanted<MediaConfig, ()> {
        let setting = |selector: &str| {
            ctx.conf
                .value(selector)
                .map(|value| value.trim().to_string())
                .unwrap_or_default()
        };
        let configured = switch_on(&setting(ENABLED));
        // logged when the switch turns on, not at each pass while it stays on (a retry asks every 30 s)
        let warn = !self.front_warned.swap(configured, Ordering::SeqCst) && configured;
        let front_only = moqui_core::edge::front_refuses(ctx.factory, ENABLED, warn);
        let wanted = media_wanted(&setting, front_only);
        match &wanted {
            Wanted::On { bind, .. } if *ctx.cause == Cause::Boot => {
                skipped_at_boot(bind, &crate::port_check::busy_ports(NAME)).map_or(wanted, Wanted::Skipped)
            }
            _ => wanted,
        }
    }

    /// Take over the node a start for the same settings made, to open its ICE-TCP port, or start a new one.
    fn start(&self, ctx: &Ctx, bind: &MediaConfig, _in_place: &()) -> Result<Option<MediaRun>, Error> {
        let node = MediaNode::start(ctx.factory, bind).map_err(Error::new)?;
        self.log_failed(node.tcp_failed.as_deref(), node.fresh);
        Ok(Some(MediaRun {
            state: state_of(node.bound, node.public, node.tcp(), node.tcp_failed.as_deref()),
            node,
        }))
    }

    /// Its stop's own work after the grace: up to 3 s for a SIP engine stopping in the same pass, the driver's, ICE-TCP's
    /// and the registration's threads, and `expire#Calls`, which ends its calls.
    fn stop_margin(&self) -> Duration {
        MEDIA_STOP_MARGIN
    }

    /// Always: the driver's channel is the process's one, so the old node stops before a new one starts (a pass for the
    /// same settings that opens the ICE-TCP port takes the node over instead, never starting another).
    fn overlaps(&self, _old: &MediaConfig, _new: &MediaConfig) -> bool {
        true
    }

    /// The SIP engine while it runs: turning call media off ends it too (it fails in the same pass).
    fn dependents(&self, ctx: &Ctx) -> Vec<String> {
        if crate::sip::running(ctx.factory) {
            vec![SIP_DEPENDS.to_string()]
        } else {
            Vec::new()
        }
    }

    fn target(&self, bind: &MediaConfig) -> Option<Target> {
        Some(Target::optional(
            NAME,
            PORT,
            bind.bind.ip(),
            bind.bind.port(),
            Proto::Udp,
        ))
    }
}

#[cfg(test)]
#[path = "media_tests.rs"]
mod tests;
