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

//! The edge node's XMPP federation entry, "XMPP federation (edge)" (plans/archive/JMP-Chat.md J4): on a dedicated edge node
//! that takes links, `edge@xmpp-s2s-port` (on `edge@xmpp-s2s-host`) is the s2s port of its paired nodes' XMPP
//! domains, and its streams carry their stanzas both ways ([`crate::xmpp::edge_s2s`]). Off while the port is empty,
//! behind a front node (which takes the ports), and on an all-in-one node, whose own XMPP server federates for its
//! paired nodes too. The streams' other settings are the `xmpp-server` ones (`s2s-rate`, `s2s-ca-file`,
//! `dialback-secret` and the rest). A change of any starts it again.

use std::net::SocketAddr;
use std::sync::Arc;
use std::time::Duration;

use moqui_core::startup::State;
use moqui_lib::error::Error;
use moqui_xmpp::s2s::S2s;
use tokio::net::TcpListener;
use tokio::sync::watch;

use super::{Ctx, Listener, Running, Stage, StopHow, StopPhase, Wanted};
use crate::held::Held;
use crate::port_check::{Proto, Target};
use crate::xmpp::edge_s2s::{EdgeRoutes, NO_DOMAIN};
use crate::xmpp::s2s::{self, S2sBind};

/// The startup report's name.
pub(crate) const NAME: &str = super::xmpp_s2s_name();
/// The port and its host.
pub(crate) const PORT: &str = "edge@xmpp-s2s-port";
pub(crate) const HOST: &str = "edge@xmpp-s2s-host";

/// The settings the entry reads.
const SELECTORS: [&str; 12] = [
    PORT,
    HOST,
    s2s::DIALBACK_SECRET,
    s2s::SELECTORS[0],
    s2s::SELECTORS[1],
    s2s::SELECTORS[2],
    s2s::SELECTORS[3],
    s2s::SELECTORS[4],
    s2s::SELECTORS[5],
    s2s::SELECTORS[6],
    s2s::SELECTORS[7],
    s2s::SELECTORS[8],
];

/// How long its bind may take.
const BIND_LIMIT: Duration = Duration::from_secs(30);
/// Streams from one source at once, and in all.
const PER_SOURCE: usize = 20;
const MAX_STREAMS: usize = 10_000;

/// What the edge node's federation wants of the conf `setting` reads (trimmed), with its dialback secret: its port
/// and the streams' settings, off while `edge@xmpp-s2s-port` is empty and Failed when it is not a port.
pub(super) fn edge_s2s_wanted(setting: &dyn Fn(&str) -> String, dialback_secret: &str) -> Wanted<S2sBind, ()> {
    let port = setting(PORT);
    if port.is_empty() {
        return Wanted::Off(format!("{PORT} is not set"));
    }
    if port.parse::<u16>().is_err() {
        return Wanted::Failed(format!("{PORT} {port} is not a port"));
    }
    // the xmpp-server streams' settings, with the edge node's own port, switched on
    let edge_setting = |selector: &str| match selector {
        s2s::ENABLED => "true".to_string(),
        s2s::PORT => setting(PORT),
        s2s::THROUGH_EDGE => String::new(),
        "xmpp-server@s2s-host" => setting(HOST),
        other => setting(other),
    };
    let mut problems = Vec::new();
    match S2sBind::of(&edge_setting, "", dialback_secret, &mut problems) {
        Some(bind) => {
            for problem in problems {
                tracing::warn!("{NAME}: {problem}");
            }
            Wanted::On { bind, in_place: () }
        }
        None => Wanted::Off("federation is off".to_string()),
    }
}

/// The edge node's federation while it runs.
pub(crate) struct EdgeS2sRun {
    s2s: Arc<S2s>,
    _routes: Arc<EdgeRoutes>,
    address: SocketAddr,
    accept: watch::Sender<bool>,
    held: Arc<Held>,
}

impl Running<()> for EdgeS2sRun {
    fn state(&self) -> State {
        let domains: Vec<String> = self
            .s2s
            .domains()
            .into_iter()
            .filter(|domain| domain != NO_DOMAIN)
            .collect();
        State::On(if domains.is_empty() {
            format!("tcp {}, no paired node has an XMPP domain yet", self.address)
        } else {
            format!("tcp {}, for {}", self.address, domains.join(", "))
        })
    }

    fn address(&self) -> Option<SocketAddr> {
        Some(self.address)
    }

    fn begin_stop(&mut self, _how: StopHow) {
        self.accept.send_replace(true);
        self.s2s.stop();
    }

    fn released(&mut self, wait: Duration) -> bool {
        self.held.released(wait)
    }

    fn finished(&mut self, wait: Duration) -> bool {
        self.held.finished(wait)
    }

    fn connections(&self) -> Option<usize> {
        Some(self.held.connections())
    }
}

/// The edge node's XMPP federation.
#[derive(Default)]
pub(crate) struct EdgeS2s;

impl Listener for EdgeS2s {
    type Bind = S2sBind;
    type InPlace = ();
    type Run = EdgeS2sRun;

    fn name(&self) -> &'static str {
        NAME
    }

    fn stage(&self) -> Stage {
        Stage::Web
    }

    fn stop_phase(&self) -> StopPhase {
        StopPhase::Web
    }

    fn live(&self) -> bool {
        true
    }

    fn selectors(&self) -> &'static [&'static str] {
        &SELECTORS
    }

    /// Not yet before the web listeners' context (the edge server); off on a node that takes no links, behind a front
    /// node, and on an all-in-one node.
    fn wanted(&self, ctx: &Ctx) -> Wanted<S2sBind, ()> {
        let Some(web) = ctx.web else {
            return Wanted::NotYet;
        };
        let Some(tunnels) = web.edge_tunnels() else {
            return Wanted::Off("this node takes no links".to_string());
        };
        if !tunnels.server.config().front {
            return Wanted::Off("instance@node-role edge has no ports: its front node takes them".to_string());
        }
        if moqui_core::edge::settings(ctx.factory).all_in_one() {
            return Wanted::Off(
                "an all-in-one node's own XMPP server federates for its paired nodes (xmpp-server@s2s-enabled)"
                    .to_string(),
            );
        }
        let setting = |selector: &str| {
            ctx.conf
                .value(selector)
                .map(|value| value.trim().to_string())
                .unwrap_or_default()
        };
        let dialback_secret = if setting(PORT).is_empty() {
            String::new()
        } else {
            match ctx.factory.secret(s2s::DIALBACK_SECRET) {
                Ok(key) => key.map(|key| key.trim().to_string()).unwrap_or_default(),
                Err(err) => {
                    tracing::warn!("{NAME}: {} could not be read: {err}", s2s::DIALBACK_SECRET);
                    String::new()
                }
            }
        };
        edge_s2s_wanted(&setting, &dialback_secret)
    }

    fn start(&self, ctx: &Ctx, bind: &S2sBind, _in_place: &()) -> Result<Option<EdgeS2sRun>, Error> {
        let Some(web) = ctx.web else {
            return Ok(None);
        };
        let Some((host, port)) = bind.listen.clone() else {
            return Ok(None);
        };
        let handle = web.handle();
        let routes = EdgeRoutes::start(ctx.factory, Vec::new());
        let s2s = s2s::streams(
            handle,
            ctx.factory.runtime_dir(),
            vec![NO_DOMAIN.to_string()],
            bind,
            Arc::clone(&routes) as Arc<dyn moqui_xmpp::Router>,
        )
        .map_err(Error::new)?;
        let target = Target::optional(NAME, PORT, &host, port, Proto::Tcp);
        let listener =
            crate::edge::on_runtime(handle, BIND_LIMIT, async move { TcpListener::bind((host, port)).await })
                .map_err(Error::new)?
                .map_err(|err| Error::new(crate::port_check::explain(&target, &err)))?;
        let address = listener
            .local_addr()
            .map_err(|err| Error::new(format!("the s2s port has no address: {err}")))?;
        // once the port is bound: a port that does not bind leaves the streams that run in their place
        routes.attach(&s2s);
        routes.keep_fresh(&s2s, handle);
        crate::xmpp::blocks::keep(ctx.factory, &s2s.limits.blocks, handle);
        let held = Arc::new(Held::default());
        let (accept, accepting) = watch::channel(false);
        let looping = held.hold_loop();
        handle.spawn(s2s::accept_loop(
            listener,
            Arc::clone(&s2s),
            Arc::downgrade(ctx.factory),
            moqui_lib::source_guard::SourceSlots::new(MAX_STREAMS, PER_SOURCE),
            Arc::clone(&held),
            accepting,
            looping,
        ));
        tracing::info!("{NAME}: server to server on {address}, for the paired nodes' XMPP domains");
        Ok(Some(EdgeS2sRun {
            s2s,
            _routes: routes,
            address,
            accept,
            held,
        }))
    }

    fn overlaps(&self, old: &S2sBind, new: &S2sBind) -> bool {
        match (&old.listen, &new.listen) {
            (Some((_, old)), Some((_, new))) => old == new && *old != 0,
            _ => false,
        }
    }

    fn target(&self, bind: &S2sBind) -> Option<Target> {
        let (host, port) = bind.listen.as_ref()?;
        Some(Target::optional(NAME, PORT, host, *port, Proto::Tcp))
    }
}

#[cfg(test)]
#[path = "xmpp_s2s_tests.rs"]
mod tests;
