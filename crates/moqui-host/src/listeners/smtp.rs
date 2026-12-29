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

//! The SMTP listener's entry (plans/archive/Runtime-Config.md §3.1, §3.2, RC8), live: `smtp-server@enabled` starts and stops it
//! while the server runs, and a change of its address, its protocol or its STARTTLS certificate binds it again
//! ([`SmtpBind`]: the certificate is read when it binds), while the rest of `smtp-server` (the allowed addresses, the
//! hostname, internet mode, the authserv-id, the limits and timeouts, PROXY, the plus separator, spam fields, chunking,
//! DSN) applies to the next session, each session keeping the settings it started with. Its stop takes no new
//! connection and lets its port go at once, and tells its sessions 421 after the grace, or at once with "end connections
//! now". On but missing what it needs (no allowed addresses, PROXY with no proxy named, a protocol that is none, `require-tls` without
//! `starttls`) it is a Failed row naming it (§3.2); a front node never runs it (plans/archive/Edge-Node2.md §4.7). The
//! webroot webapp's `http-host`, the hostname while `hostname` is empty, is read at each pass but is not its own
//! setting, so a change of it alone waits for the next pass.
//!
//! When nothing runs its address and the taker of a front link's tunnels go ([`Listener::published`]), so an edge
//! node's offer and Hello say whether it takes mail as the listener is now ([`crate::smtp::running`]).

use std::net::SocketAddr;
use std::sync::atomic::{AtomicBool, Ordering};
use std::time::Duration;

use moqui_core::context::conf_env::switch_on;
use moqui_core::listeners::Cause;
use moqui_core::startup::State;
use moqui_lib::error::Error;

use super::{Ctx, EndNow, Listener, Now, Running, Stage, StopHow, StopPhase, Wanted};
use crate::port_check::{Proto, Target};
use crate::smtp::{SmtpBind, SmtpConfig, SmtpServer};

/// The startup report's name, as [`moqui_core::listeners::SWITCHES`] has it.
const NAME: &str = crate::smtp::LISTENER;

/// Its switch and port (plans/archive/Runtime-Config.md §3.2).
const ENABLED: &str = "smtp-server@enabled";
const PORT: &str = "smtp-server@listen-port";

/// The webroot webapp's host name, the listener's hostname while `smtp-server@hostname` is empty.
const HTTP_HOST: &str = "webapp-list/webapp[webroot]@http-host";

/// The settings the entry reads: what needs a new bind, then what applies to the next session.
const SELECTORS: [&str; 28] = [
    ENABLED,
    PORT,
    "smtp-server@listen-host",
    "smtp-server@protocol",
    "smtp-server@starttls",
    "smtp-server@tls-cert-file",
    "smtp-server@tls-key-file",
    "smtp-server@hostname",
    "smtp-server@allowed-addresses",
    "smtp-server@internet",
    "smtp-server@require-tls",
    "smtp-server@authserv-id",
    "smtp-server@spam-headers",
    "smtp-server@plus-separator",
    "smtp-server@proxy-protocol",
    "smtp-server@proxy-addresses",
    "smtp-server@max-message-size",
    "smtp-server@max-recipients",
    "smtp-server@max-connections",
    "smtp-server@command-timeout",
    "smtp-server@session-timeout",
    "smtp-server@chunking",
    "smtp-server@dsn",
    "smtp-server@max-connections-per-ip",
    "smtp-server@connections-per-minute",
    "smtp-server@rspamd-url",
    "smtp-server@internet-messages-per-hour",
    "smtp-server@internet-bytes-per-hour",
];

/// How long a bind on the edge runtime may take before it is given up.
const BIND_LIMIT: Duration = Duration::from_secs(30);

/// What the SMTP listener wants of the running conf `setting` reads (by selector): off on a front node (`front_only`)
/// and while its switch is off; Failed naming what is missing or wrong while it is on but cannot run; else its bind and
/// its settings. `edge_node` and `http_host` are what its authserv-id and hostname fall back to
/// ([`SmtpConfig::from_setting`]).
pub(super) fn smtp_wanted(
    setting: &dyn Fn(&str) -> Option<String>,
    front_only: bool,
    edge_node: bool,
    http_host: &str,
) -> Wanted<SmtpBind, SmtpConfig> {
    if front_only {
        return Wanted::Off(moqui_core::edge::FRONT_ONLY.to_string());
    }
    let text = |name: &str| {
        setting(&format!("smtp-server@{name}"))
            .map(|value| value.trim().to_string())
            .unwrap_or_default()
    };
    if !switch_on(&text("enabled")) {
        return Wanted::Off(format!("{ENABLED} is false"));
    }
    match SmtpConfig::from_setting(&text, edge_node, http_host) {
        Ok(Some(config)) => Wanted::On {
            bind: config.bind(),
            in_place: config,
        },
        Ok(None) => Wanted::Off(format!("{ENABLED} is false")),
        Err(err) => Wanted::Failed(err.message().to_string()),
    }
}

/// The row of a bind at `address` with `config` applied: what its bind lacks of the settings in place, said, as after
/// a STARTTLS certificate that did not load kept the old bind (`tls`: the bind offers STARTTLS). `require-tls` is in
/// force only where STARTTLS is offered, so mail is refused with 530 on no bind that cannot offer it.
pub(super) fn state_of(address: SocketAddr, config: &SmtpConfig, tls: bool) -> State {
    let note = match (config.starttls, config.require_tls, tls) {
        (true, true, false) => "; STARTTLS is not offered on this bind and require-tls is not in force",
        (true, false, false) => "; STARTTLS is not offered on this bind",
        (false, true, false) => "; require-tls is not in force: this bind offers no STARTTLS",
        _ => "",
    };
    State::On(format!("tcp {address}{note}"))
}
/// The port target of `bind`, for a failed bind's explanation and the pre-check.
fn target_of(bind: &SmtpBind) -> Target {
    Target::optional(NAME, PORT, &bind.host, bind.port, Proto::Tcp)
}

/// A bind of the SMTP listener, as the registry holds it.
pub(crate) struct SmtpRun {
    server: SmtpServer,
    /// Its bind offers STARTTLS.
    tls: bool,
    state: State,
}

impl Running<SmtpConfig> for SmtpRun {
    fn state(&self) -> State {
        self.state.clone()
    }

    fn address(&self) -> Option<SocketAddr> {
        Some(self.server.address())
    }

    /// The next session reads the new settings; the sessions open keep theirs.
    fn apply(&mut self, config: &SmtpConfig) {
        self.server.apply(config);
        self.state = state_of(self.server.address(), config, self.tls);
    }

    fn begin_stop(&mut self, how: StopHow) {
        self.server.begin_stop(super::grace_of(how));
    }

    fn end_now(&self) -> Option<EndNow> {
        Some(self.server.end_now_handle())
    }

    fn released(&mut self, wait: Duration) -> bool {
        self.server.released(wait)
    }

    fn finished(&mut self, wait: Duration) -> bool {
        self.server.finished(wait)
    }

    fn connections(&self) -> Option<usize> {
        Some(self.server.sessions())
    }
}

/// The SMTP listener. On a front node its refusal is logged once each time its switch is turned on.
#[derive(Default)]
pub(crate) struct Smtp {
    front_warned: AtomicBool,
}

impl Smtp {
    pub(crate) fn new() -> Self {
        Self::default()
    }
}

impl Listener for Smtp {
    type Bind = SmtpBind;
    type InPlace = SmtpConfig;
    type Run = SmtpRun;

    fn name(&self) -> &'static str {
        NAME
    }

    fn stage(&self) -> Stage {
        Stage::Comms
    }

    fn stop_phase(&self) -> StopPhase {
        StopPhase::AfterFactory
    }

    /// First after the factory, before SSH and the cluster port, as today.
    fn stop_rank(&self) -> u8 {
        0
    }

    fn live(&self) -> bool {
        true
    }

    fn selectors(&self) -> &'static [&'static str] {
        &SELECTORS
    }

    /// From the pass's reading of the running conf; a front node's refusal is logged while its switch is on, and a port
    /// busy at the start check is skipped at boot and tried again by a later pass.
    fn wanted(&self, ctx: &Ctx) -> Wanted<SmtpBind, SmtpConfig> {
        let setting = |selector: &str| ctx.conf.value(selector);
        let settings = moqui_core::edge::settings(ctx.factory);
        // a front node's port 25 is a TCP port to its pool, never this listener (plans/archive/Edge-Node2.md §4.7)
        let configured = switch_on(&setting(ENABLED).unwrap_or_default());
        // logged when the switch turns on, not at each pass while it stays on (a retry asks every 30 s)
        let warn = !self.front_warned.swap(configured, Ordering::SeqCst) && configured;
        let front_only = moqui_core::edge::front_refuses(ctx.factory, ENABLED, warn);
        let http_host = setting(HTTP_HOST).unwrap_or_default();
        let wanted = smtp_wanted(&setting, front_only, settings.edge_node(), &http_host);
        if matches!(wanted, Wanted::On { .. }) && *ctx.cause == Cause::Boot {
            if let Some(busy) = crate::port_check::busy(NAME) {
                return Wanted::Skipped(busy);
            }
        }
        wanted
    }

    fn start(&self, ctx: &Ctx, bind: &SmtpBind, config: &SmtpConfig) -> Result<Option<SmtpRun>, Error> {
        // the certificate first, so a listener that cannot offer STARTTLS binds nothing
        let tls = crate::smtp::tls_acceptor(ctx.factory.runtime_dir(), bind)?;
        let target = target_of(bind);
        // host and port apart, so an IPv6 address needs no brackets
        let address = (bind.host.clone(), bind.port);
        let bound = super::worker::on_runtime(&crate::edge::handle(), BIND_LIMIT, async move {
            tokio::net::TcpListener::bind(address).await
        })
        .map_err(Error::new)?
        .map_err(|err| Error::new(crate::port_check::explain(&target, &err)))?;
        let offers_tls = tls.is_some();
        let server = crate::smtp::serve_on(ctx.factory, bound, config, tls)?;
        Ok(Some(SmtpRun {
            state: state_of(server.address(), config, offers_tls),
            tls: offers_tls,
            server,
        }))
    }

    fn overlaps(&self, old: &SmtpBind, new: &SmtpBind) -> bool {
        super::host_overlaps((&old.host, old.port), (&new.host, new.port))
    }

    fn target(&self, bind: &SmtpBind) -> Option<Target> {
        Some(target_of(bind))
    }

    /// While a bind runs it keeps its address and tunnel taker (its start set them); with nothing running they go.
    fn published(&self, ctx: &Ctx, now: Now<'_, SmtpConfig>) {
        match now {
            Now::Running(_) => {}
            Now::Off(_) | Now::Failed | Now::NotYet => crate::smtp::now_off(ctx.factory),
        }
    }
}

#[cfg(test)]
#[path = "smtp_tests.rs"]
mod tests;
