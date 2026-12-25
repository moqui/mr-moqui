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

//! The SIP engine's entry (plans/archive/Runtime-Config.md §3.1, §3.2, RC8), live, after call media in the entries' order:
//! `sip-server@enabled` starts and stops it while the server runs. Every `sip-server` setting it reads is one its user
//! agent takes at its start (the listeners, the realm phones register in, the flood caps of its request gate, the
//! registrar's limits, the public address in its headers, the CA for TLS to trunks, the RTP ports), so a change of any
//! starts the engine again ([`SipSettings`]); it has nothing in place. Its command channel is the process's one, so a new
//! engine never runs beside the old: every change stops the old first ([`Listener::overlaps`] is always true), which
//! ends its calls.
//!
//! It needs call media, where a phone leg's audio joins its call's room: with call media not running (off, Failed or
//! skipped) it is a Failed row naming it (§3.2), and as call media turns on or off in a pass, it starts or fails in the
//! same pass. On but missing what it needs (a setting that does not parse, every address bound with no public address,
//! RTP ports that are no range) it is Failed too; a front node never runs it. Each listener (UDP, TCP, TLS) opens on its
//! own: one that does not (TLS with no certificate in `runtime/cert` among them) is named on the row and is
//! [`Running::incomplete`], so the registry's retry starts the engine again with the same settings, which takes the
//! running engine over and opens only what it lacks (RC11-d), its calls and trunk registrations going on; the start
//! fails only when none opens, and the boot leaves it out only when every port it sets was busy at the start check. A
//! listener that stays missing (TLS with no certificate) has the retry try it every 30 s while SIP is on, logged once
//! for each reason, the row On with it as its last error. Its stop registers it draining (the voice services route no
//! new call to it), refuses a call that still comes (503) and dials, keeps the calls through the grace, or none with
//! "end connections now" (for it or for call media) and at the process stop, then hangs them up and tells the voice
//! services each ended; a live stop lets its trunks' registrations go too; last it removes its row and lets its ports
//! go (`sip::SipNode`).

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
use crate::sip::{SipNode, SipSettings};

/// The startup report's name, as [`moqui_core::listeners::SWITCHES`] has it.
const NAME: &str = crate::sip::LISTENER;

/// Its switch and ports (plans/archive/Runtime-Config.md §3.2).
const ENABLED: &str = "sip-server@enabled";
const PORT: &str = "sip-server@port";
const TLS_PORT: &str = "sip-server@tls-port";

/// How long the SIP engine's stop may take past its grace ([`Listener::stop_margin`]).
const SIP_STOP_MARGIN: Duration = Duration::from_secs(10);

/// Why it does not run while call media does not (plans/archive/Runtime-Config.md §3.2).
pub(super) const MEDIA_OFF: &str =
    "call media is not running: phone calls need this server's call media (media-server@enabled)";

/// The settings the entry reads, each of which starts the engine again.
const SELECTORS: [&str; 23] = [
    ENABLED,
    PORT,
    "sip-server@host",
    TLS_PORT,
    "sip-server@tls-host",
    "sip-server@tls-ca-file",
    "sip-server@rtp-ports",
    "sip-server@rtp-host",
    "sip-server@public-address",
    "sip-server@domain",
    "sip-server/limits@request-rate",
    "sip-server/limits@request-burst",
    "sip-server/limits@max-transactions",
    "sip-server/limits@max-connections",
    "sip-server/limits@max-connections-per-source",
    "sip-server/limits@max-connections-per-unknown-source",
    "sip-server/limits@max-unknown-connections",
    "sip-server/limits@unauthenticated-seconds",
    "sip-server/registrar@enabled",
    "sip-server/registrar@min-expires",
    "sip-server/registrar@max-expires",
    "sip-server/registrar@default-expires",
    "sip-server/registrar@nat-expires",
];

/// What the SIP engine wants of the running conf `setting` reads (by selector, trimmed, empty when unset): off while its
/// switch is off and on a front node (`front_only`); Failed naming what is wrong while it is on but cannot run, call
/// media not running (`media_running`) among them; else the settings it starts with.
pub(super) fn sip_wanted(
    setting: &dyn Fn(&str) -> String,
    front_only: bool,
    media_running: bool,
) -> Wanted<SipSettings, ()> {
    if !switch_on(&setting(ENABLED)) {
        return Wanted::Off(format!("{ENABLED} is false"));
    }
    if front_only {
        return Wanted::Off(moqui_core::edge::FRONT_ONLY.to_string());
    }
    let settings = match crate::sip::settings_from(setting) {
        Ok(Some(settings)) => settings,
        Ok(None) => return Wanted::Off(format!("{ENABLED} is false")),
        Err(err) => return Wanted::Failed(err),
    };
    if !media_running {
        return Wanted::Failed(MEDIA_OFF.to_string());
    }
    match crate::sip::refusal(&settings) {
        Some(why) => Wanted::Failed(why),
        None => Wanted::On {
            bind: settings,
            in_place: (),
        },
    }
}

/// The ports `settings` sets: UDP and TCP on the one, and TLS.
fn ports_of(settings: &SipSettings) -> Vec<u16> {
    [settings.listen, settings.tls]
        .into_iter()
        .flatten()
        .map(|address| address.port())
        .collect()
}

/// Why the boot leaves the engine out: every listener `settings` sets was busy at the start check, as `busy` lists their
/// ports (`sip-server@port` twice, for UDP and TCP).
pub(super) fn skipped_at_boot(settings: &SipSettings, busy: &[u16]) -> Option<String> {
    let set = ports_of(settings);
    let mut needed = set.clone();
    needed.extend(settings.listen.map(|listen| listen.port()));
    if set.is_empty() || set.contains(&0) || !super::all_busy(&needed, busy) {
        return None;
    }
    let ports: Vec<String> = set.iter().map(ToString::to_string).collect();
    Some(match ports.as_slice() {
        [one] => format!("port {one} was busy at the start check"),
        _ => format!("ports {} were busy at the start check", ports.join(" and ")),
    })
}

/// The row of an engine with `bound` open: its listeners, then those that did not open.
pub(super) fn state_of(bound: &moqui_sip::ua::Bound, failed: &[String]) -> State {
    let mut text = [("udp", bound.udp), ("tcp", bound.tcp), ("tls", bound.tls)]
        .iter()
        .filter_map(|(kind, address)| address.map(|address| format!("{kind} {address}")))
        .collect::<Vec<_>>()
        .join(", ");
    for note in failed {
        text = format!("{text}; {note}, which the retry opens");
    }
    State::On(text)
}

/// A start of the SIP engine, as the registry holds it: the engine it started, or took over to open a listener it lacked
/// ([`SipNode`], whose runs are counted on the engine as call media's are on its node). Its stop stops the engine only
/// while no newer run holds it; one that left it to a newer run (the registry's refill) stopped nothing, so it has
/// nothing to end now and has finished at once, and dropped it lets the engine go to that run.
pub(crate) struct SipRun {
    node: SipNode,
    state: State,
}

impl Running<()> for SipRun {
    fn state(&self) -> State {
        self.state.clone()
    }

    /// Its UDP listener's, else its TCP or TLS one's.
    fn address(&self) -> Option<SocketAddr> {
        self.node.bound.udp.or(self.node.bound.tcp).or(self.node.bound.tls)
    }

    fn tcp_addresses(&self) -> Vec<SocketAddr> {
        [self.node.bound.tcp, self.node.bound.tls]
            .into_iter()
            .flatten()
            .collect()
    }

    /// A live stop (not the process's) lets the engine's trunk registrations go too.
    fn begin_stop(&mut self, how: StopHow) {
        self.node.begin_stop(super::grace_of(how), how != StopHow::Process);
    }

    fn end_now(&self) -> Option<EndNow> {
        self.node.end_now_handle()
    }

    /// Its ports go with its calls, after the grace: the user agent carries both on the same sockets.
    fn released(&mut self, wait: Duration) -> bool {
        self.node.finished(wait)
    }

    fn finished(&mut self, wait: Duration) -> bool {
        self.node.finished(wait)
    }

    /// The listeners that did not open: the registry keeps them as the last error, and its retry starts SIP again with
    /// the same settings, which takes this engine over and tries only those.
    fn incomplete(&self) -> Option<String> {
        (!self.node.failed.is_empty()).then(|| self.node.failed.join("; "))
    }
}

/// The SIP engine. On a front node its refusal is logged once each time its switch is turned on.
#[derive(Default)]
pub(crate) struct Sip {
    front_warned: AtomicBool,
    /// Why each listener last did not open on the engine that runs, so a retry that fails the same way logs nothing new.
    failing: Mutex<Vec<String>>,
}

impl Sip {
    pub(crate) fn new() -> Self {
        Self::default()
    }

    /// Log the listeners that did not open whose reason is new ([`Sip::newly_failing`]).
    fn log_failed(&self, failed: &[String], fresh: bool) {
        for reason in self.newly_failing(failed, fresh) {
            tracing::error!("SIP: a listener did not open, the others go on, and the retry opens it: {reason}");
        }
    }

    /// Of the listeners that did not open, `failed`, those whose reason is new since the last start, or all of them for
    /// an engine that is new (`fresh`: started after SIP was off, Failed or stopped for other settings, not taken over);
    /// `failed` is kept for the next.
    fn newly_failing<'a>(&self, failed: &'a [String], fresh: bool) -> Vec<&'a str> {
        let mut failing = lock(&self.failing);
        if fresh {
            failing.clear();
        }
        let new = failed
            .iter()
            .filter(|reason| !failing.contains(reason))
            .map(String::as_str)
            .collect();
        *failing = failed.to_vec();
        new
    }
}

impl Listener for Sip {
    type Bind = SipSettings;
    type InPlace = ();
    type Run = SipRun;

    fn name(&self) -> &'static str {
        NAME
    }

    fn stage(&self) -> Stage {
        Stage::Comms
    }

    fn stop_phase(&self) -> StopPhase {
        StopPhase::BeforeFactory
    }

    /// After XMPP, and finished before call media begins to stop: its legs are in call media.
    fn stop_rank(&self) -> u8 {
        1
    }

    fn live(&self) -> bool {
        true
    }

    fn selectors(&self) -> &'static [&'static str] {
        &SELECTORS
    }

    /// From the pass's reading of the running conf, and call media as it runs after its own entry acted in this pass;
    /// a front node's refusal is logged when the switch turns on, and the ports all busy at the start check skip it at
    /// boot.
    fn wanted(&self, ctx: &Ctx) -> Wanted<SipSettings, ()> {
        let setting = |selector: &str| {
            ctx.conf
                .value(selector)
                .map(|value| value.trim().to_string())
                .unwrap_or_default()
        };
        let configured = switch_on(&setting(ENABLED));
        let warn = !self.front_warned.swap(configured, Ordering::SeqCst) && configured;
        let front_only = moqui_core::edge::front_refuses(ctx.factory, ENABLED, warn);
        let wanted = sip_wanted(&setting, front_only, crate::rtc::running(ctx.factory).is_some());
        match &wanted {
            Wanted::On { bind, .. } if *ctx.cause == Cause::Boot => {
                skipped_at_boot(bind, &crate::port_check::busy_ports(NAME)).map_or(wanted, Wanted::Skipped)
            }
            _ => wanted,
        }
    }

    /// Take over the engine a start for the same settings made, to open the listeners it lacks, or start a new one.
    fn start(&self, ctx: &Ctx, settings: &SipSettings, _in_place: &()) -> Result<Option<SipRun>, Error> {
        let node = SipNode::start(ctx.factory, settings).map_err(Error::new)?;
        self.log_failed(&node.failed, node.fresh);
        Ok(Some(SipRun {
            state: state_of(&node.bound, &node.failed),
            node,
        }))
    }

    /// Its legs are in call media: "end connections now" asked of call media ends its calls at once too.
    fn depends_on(&self) -> &'static [&'static str] {
        &[crate::rtc::LISTENER]
    }

    /// Its stop's own work after the grace: hanging its calls up and telling the services (up to 2.5 s), its trunks'
    /// unregistration on a live stop (up to 2 s), the registration's last act and the runtime's stop (up to 2 s).
    fn stop_margin(&self) -> Duration {
        SIP_STOP_MARGIN
    }

    /// Always: the engine's channel is the process's one, so the old engine stops before a new one starts (a pass for the
    /// same settings that opens a listener it lacks takes the engine over instead, never starting another).
    fn overlaps(&self, _old: &SipSettings, _new: &SipSettings) -> bool {
        true
    }

    fn target(&self, settings: &SipSettings) -> Option<Target> {
        match (settings.listen, settings.tls) {
            (Some(listen), _) => Some(Target::optional(NAME, PORT, listen.ip(), listen.port(), Proto::Udp)),
            (None, Some(tls)) => Some(Target::optional(NAME, TLS_PORT, tls.ip(), tls.port(), Proto::Tcp)),
            (None, None) => None,
        }
    }
}

#[cfg(test)]
#[path = "sip_tests.rs"]
mod tests;
