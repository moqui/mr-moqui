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

//! The switches of the services carried on the web listeners (plans/archive/Runtime-Config.md §3.8, RC9). Each route of such a
//! service is mounted always, behind [`gated`]: on each request it reads its switch from the running conf
//! ([`moqui_core::listeners::SubService::on`], a lookup in the merged conf the factory keeps and a conf reload builds
//! again; MCP, A2A and the gateway under the LLM facade's switch as the agent runtime started, as their handlers read
//! it), and while the switch is off the request goes to the screens, its body dropped unread (SEC-AI-88), as a path the
//! host does not know does, so an off service answers the same 404 and says nothing of itself. While it is on, the request carries the switch's
//! turn-off signal ([`TurnedOff`]): a long-lived handler ends its socket on it beside its listener's closing
//! ([`super::Closing`]), a handler still working is dropped, and a response that streams (a download, a clone, an event
//! stream) is cut. The signal fires once each time a switch turns off: when the conf-reload hook of the `routes` group
//! (or of the `listeners` group, for the OTLP receiver's switches) finds it off, or a request finds it off first (a live
//! override of Monitor › Settings, which runs no hook). A switch turned on serves the next request. Auth, origin checks
//! and rate limits are each handler's own and run as before for a service that is on.

use std::future::Future;
use std::net::SocketAddr;
use std::pin::Pin;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex};
use std::task::{Context, Poll};

use axum::extract::{ConnectInfo, Request, State};
use axum::middleware::Next;
use axum::response::Response;
use axum::Router;
use hyper::body::Body as _;
use moqui_core::context::ExecutionContextFactory;
use moqui_core::listeners::{carried, SubService};
use tokio::sync::watch;

use super::HttpState;

/// A service carried on the web listeners, which its route group names.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum Carried {
    Notws,
    Termws,
    Agentws,
    Dav,
    GitHttp,
    CiRunner,
    Mcp,
    A2a,
    Gateway,
    Webhooks,
    XmppWebsocket,
    Otlp,
    OtlpGrpc,
}

/// How many [`Carried`] there are.
const COUNT: usize = 13;

impl Carried {
    pub(crate) const ALL: [Carried; COUNT] = [
        Self::Notws,
        Self::Termws,
        Self::Agentws,
        Self::Dav,
        Self::GitHttp,
        Self::CiRunner,
        Self::Mcp,
        Self::A2a,
        Self::Gateway,
        Self::Webhooks,
        Self::XmppWebsocket,
        Self::Otlp,
        Self::OtlpGrpc,
    ];

    /// Its service as core lists it, with its switch.
    pub(crate) fn service(self) -> &'static SubService {
        match self {
            Self::Notws => &carried::NOTWS,
            Self::Termws => &carried::TERMWS,
            Self::Agentws => &carried::AGENTWS,
            Self::Dav => &carried::DAV,
            Self::GitHttp => &carried::GIT_HTTP,
            Self::CiRunner => &carried::CI_RUNNER,
            Self::Mcp => &carried::MCP,
            Self::A2a => &carried::A2A,
            Self::Gateway => &carried::GATEWAY,
            Self::Webhooks => &carried::WEBHOOKS,
            Self::XmppWebsocket => &carried::XMPP_WEBSOCKET,
            Self::Otlp => &carried::OTLP,
            Self::OtlpGrpc => &carried::OTLP_GRPC,
        }
    }

    /// Whether this host has its routes: its feature is built.
    pub(crate) fn built(self) -> bool {
        match self {
            Self::Notws | Self::Dav | Self::Webhooks => true,
            Self::Termws => cfg!(feature = "tui"),
            Self::Agentws => cfg!(feature = "code"),
            Self::GitHttp | Self::CiRunner => cfg!(feature = "git"),
            Self::Mcp | Self::A2a | Self::Gateway => cfg!(feature = "llm"),
            Self::XmppWebsocket => cfg!(feature = "xmpp"),
            Self::Otlp => cfg!(feature = "telemetry"),
            Self::OtlpGrpc => cfg!(feature = "grpc"),
        }
    }

    fn index(self) -> usize {
        self as usize
    }
}

/// The signal a request on a carried route holds: it changes once each time the service's switch turns off.
#[derive(Clone)]
pub(crate) struct TurnedOff(pub(crate) watch::Receiver<u64>);

/// What the routes of one factory last found of each switch, and the signal each fires as it turns off.
pub(crate) struct Switches {
    on: [AtomicBool; COUNT],
    off: [watch::Sender<u64>; COUNT],
    /// Held while a turn is taken in, so what follows a switch is applied in the order its turns were.
    turning: Mutex<()>,
    hooked: AtomicBool,
    /// The LLM facade's own switch as its agent runtime was built (`llm-facade@enabled`, restart-class): MCP, A2A and
    /// the gateway are under it, as their handlers read it (`moqui_llm::facade(..).enabled()`).
    llm_facade: AtomicBool,
}

impl Default for Switches {
    fn default() -> Self {
        Self {
            on: std::array::from_fn(|_| AtomicBool::new(false)),
            off: std::array::from_fn(|_| watch::channel(0).0),
            turning: Mutex::new(()),
            hooked: AtomicBool::new(false),
            llm_facade: AtomicBool::new(true),
        }
    }
}

impl Switches {
    /// Whether the switch of `which` is on now: its own, read from the running conf, and the one it is under, the LLM
    /// facade's as it started or the OTLP receiver's as the running conf has it.
    fn read(&self, factory: &ExecutionContextFactory, which: Carried) -> bool {
        let service = which.service();
        service.switched_on(factory)
            && match which {
                Carried::Mcp | Carried::A2a | Carried::Gateway => self.llm_facade.load(Ordering::Acquire),
                _ => service.under_switched_on(factory),
            }
    }

    /// Take in what the switch of `which` reads now, `seen` as the caller read it: turned off, its signal fires, once;
    /// turned either way, what follows from it is applied ([`follow`]). A reading that differs from what was taken in is
    /// read again under the lock, so a request's reading from before a hook ran never turns the switch back. Answers
    /// what was taken in.
    fn observe(&self, factory: &ExecutionContextFactory, which: Carried, seen: bool) -> bool {
        // a request that finds the switch as it was takes no lock
        if self.on[which.index()].load(Ordering::Acquire) == seen {
            return seen;
        }
        let _turning = moqui_lib::sync::lock(&self.turning);
        let on = self.read(factory, which);
        let was = self.on[which.index()].swap(on, Ordering::AcqRel);
        if was != on {
            if !on {
                self.off[which.index()].send_modify(|turned| *turned = turned.wrapping_add(1));
            }
            follow(factory, which, on);
            tracing::info!(
                "{} turned {} while the server runs ({})",
                which.service().title,
                if on { "on" } else { "off" },
                which.service().selector
            );
        }
        on
    }

    /// Read every switch this host built again: the conf-reload hook's work.
    fn refresh(&self, factory: &ExecutionContextFactory) {
        for which in Carried::ALL.into_iter().filter(|which| which.built()) {
            self.observe(factory, which, self.read(factory, which));
        }
    }

    /// Whether the route of `which` serves a request now: its switch, read from the running conf now, and for XMPP over
    /// WebSocket a node that runs.
    pub(crate) fn serves(&self, factory: &ExecutionContextFactory, which: Carried) -> bool {
        self.observe(factory, which, self.read(factory, which)) && node_runs(factory, which)
    }

    /// A receiver of `which`'s turn-off signal, which has seen every turn off so far.
    fn turned_off(&self, which: Carried) -> watch::Receiver<u64> {
        self.off[which.index()].subscribe()
    }
}

/// The switches of `factory`'s routes: a caller on each request keeps it rather than look it up each time.
pub(crate) fn switches(factory: &ExecutionContextFactory) -> Arc<Switches> {
    factory.extension(|_| Switches::default())
}

/// Whether XMPP over WebSocket has a node to serve: the route answers as an unknown path while none runs too.
#[cfg(feature = "xmpp")]
fn node_runs(factory: &ExecutionContextFactory, which: Carried) -> bool {
    which != Carried::XmppWebsocket || crate::xmpp::serving_of(factory).is_some()
}

#[cfg(not(feature = "xmpp"))]
fn node_runs(_factory: &ExecutionContextFactory, _which: Carried) -> bool {
    true
}

/// What follows from a switch beside its routes: the property the pages read to open `/notws` and to offer the browser
/// terminal, and the rows in the startup report of the webhooks and of the agent protocols (MCP, A2A, the gateway; one
/// this host did not build keeps its row, not in this build), so System Home's integrations say what is on now.
fn follow(factory: &ExecutionContextFactory, which: Carried, on: bool) {
    match which {
        Carried::Notws => moqui_lib::env::set_property(
            crate::notws::ENDPOINT_PROPERTY,
            if on { "/notws" } else { "" }.to_string(),
        ),
        #[cfg(feature = "tui")]
        Carried::Termws => moqui_lib::env::set_property(
            crate::termws::ENDPOINT_PROPERTY,
            if on { "/termws" } else { "" }.to_string(),
        ),
        Carried::Webhooks => crate::channels::record(factory, on),
        Carried::Mcp | Carried::A2a | Carried::Gateway if which.built() => {
            crate::startup_report::record_agent_protocol(factory, which.service(), on);
        }
        _ => {}
    }
}

/// Whether the route of `which` serves a request now ([`gated`] reads it for each request; the OTLP receiver's gRPC
/// services read it as each call comes).
pub(crate) fn serves(factory: &ExecutionContextFactory, which: Carried) -> bool {
    switches(factory).serves(factory, which)
}

/// Take in the switches of `factory` as the web listeners start: what follows from each is applied, core is told which
/// services this host built (Services and ports lists the others as not in this build), and the conf-reload hooks that
/// fire a switch's turn-off signal are registered, once.
pub(crate) fn install(factory: &Arc<ExecutionContextFactory>) {
    let taken = switches(factory);
    // the LLM facade's switch as its agent runtime is built, which core's rows show MCP, A2A and the gateway under
    #[cfg(feature = "llm")]
    {
        let facade = moqui_llm::facade(factory).enabled();
        taken.llm_facade.store(facade, Ordering::Release);
        carried::hold_under(factory, carried::LLM_FACADE.0, facade);
    }
    for which in Carried::ALL {
        let on = which.built() && taken.read(factory, which);
        taken.on[which.index()].store(on, Ordering::Release);
        follow(factory, which, on);
    }
    let mut built: Vec<&'static str> = Carried::ALL
        .into_iter()
        .filter(|which| which.built())
        .map(|which| which.service().name)
        .collect();
    if cfg!(feature = "ssh") {
        built.extend(
            [
                carried::SSH_TUI,
                carried::SSH_SFTP,
                carried::SSH_GIT,
                carried::SSH_SHELL,
            ]
            .map(|service| service.name),
        );
    }
    carried::set_built(factory, built);
    if taken.hooked.swap(true, Ordering::AcqRel) {
        return;
    }
    // the OTLP receiver's switches are the listeners' group, since the gRPC listener opens its port while one is on
    for group in [
        moqui_core::context::conf_schema::Group::Routes,
        moqui_core::context::conf_schema::Group::Listeners,
    ] {
        moqui_core::context::conf_reload::on_apply(factory, group, |factory| switches(factory).refresh(factory));
    }
}

/// The routes of a gate, with what each request of them needs.
#[derive(Clone)]
struct Gate {
    which: Carried,
    state: Arc<HttpState>,
    switches: Arc<Switches>,
}

/// `routes`, the routes of the service `which`, behind its switch: each request reads it, and goes to the screens while
/// it is off (every method: the layer wraps a route's method-not-allowed answer too).
pub(crate) fn gated(state: &Arc<HttpState>, which: Carried, routes: Router<Arc<HttpState>>) -> Router<Arc<HttpState>> {
    let gate = Gate {
        which,
        state: Arc::clone(state),
        switches: switches(&state.factory),
    };
    routes.route_layer(axum::middleware::from_fn_with_state(gate, gate_request))
}

async fn gate_request(
    State(gate): State<Gate>,
    ConnectInfo(peer): ConnectInfo<SocketAddr>,
    mut request: Request,
    next: Next,
) -> Response {
    // taken before the switch is read, so a turn off after the read is seen
    let mut off = gate.switches.turned_off(gate.which);
    if !gate.switches.serves(&gate.state.factory, gate.which) {
        // the answer of a path the host does not know: the screens', as before the route was mounted always; nothing of
        // the body is read (SEC-AI-88), and the screens' 404 does not depend on it
        return super::dispatch_screen(State(Arc::clone(&gate.state)), ConnectInfo(peer), without_body(request)).await;
    }
    request.extensions_mut().insert(TurnedOff(off.clone()));
    let response = tokio::select! {
        response = next.run(request) => response,
        () = turned_off(&mut off) => return super::plain(503, "this service was turned off"),
    };
    until_off(response, off)
}

/// `request` with no body: its body dropped unread and the headers that describe it taken out, so the screens see a
/// request with none. Over HTTP/1.1 hyper then takes what of the body has already arrived and, with more to come, closes
/// the connection after the answer, so the rest is never read as another request; over HTTP/2 the stream is reset.
fn without_body(request: Request) -> Request {
    let (mut parts, body) = request.into_parts();
    drop(body);
    for name in [
        axum::http::header::CONTENT_LENGTH,
        axum::http::header::TRANSFER_ENCODING,
        axum::http::header::CONTENT_TYPE,
    ] {
        parts.headers.remove(name);
    }
    Request::from_parts(parts, axum::body::Body::empty())
}

/// Wait for `off`'s next turn off; never, once its switches are gone with their factory.
async fn turned_off(off: &mut watch::Receiver<u64>) {
    if off.changed().await.is_err() {
        std::future::pending::<()>().await;
    }
}

/// `response` with its body cut when `off` fires: a stream ends in an error, so the client sees it cut rather than
/// complete. A body that is already whole (an answer with no body, a socket's upgrade) is left as it is.
fn until_off(response: Response, off: watch::Receiver<u64>) -> Response {
    if response.body().is_end_stream() {
        return response;
    }
    response.map(|body| {
        axum::body::Body::new(UntilOff {
            body,
            off: Some(Box::pin(async move {
                let mut off = off;
                turned_off(&mut off).await;
            })),
        })
    })
}

/// A response body that ends with an error once its service's switch turns off.
struct UntilOff {
    body: axum::body::Body,
    /// The wait for the turn off; none once it fired.
    off: Option<Pin<Box<dyn Future<Output = ()> + Send>>>,
}

impl hyper::body::Body for UntilOff {
    type Data = bytes::Bytes;
    type Error = axum::Error;

    fn poll_frame(
        self: Pin<&mut Self>,
        cx: &mut Context<'_>,
    ) -> Poll<Option<Result<hyper::body::Frame<Self::Data>, Self::Error>>> {
        let this = self.get_mut();
        let Some(off) = this.off.as_mut() else {
            return Poll::Ready(None);
        };
        if off.as_mut().poll(cx).is_ready() {
            this.off = None;
            return Poll::Ready(Some(Err(axum::Error::new("the service was turned off"))));
        }
        Pin::new(&mut this.body).poll_frame(cx)
    }

    fn is_end_stream(&self) -> bool {
        self.off.is_none() || self.body.is_end_stream()
    }

    fn size_hint(&self) -> hyper::body::SizeHint {
        self.body.size_hint()
    }
}

/// The closing a long-lived handler of a carried route ends on: its listener's (`closing`, [`super::closing_of`]) or
/// its switch's turn off, whichever comes first. A task waits for either and ends as the handler lets the receiver go.
/// The receiver has seen nothing yet, so one taken after its listener began closing sees that as a change.
pub(crate) fn closing_with(closing: watch::Receiver<bool>, off: watch::Receiver<u64>) -> watch::Receiver<bool> {
    let (tx, rx) = watch::channel(false);
    tokio::spawn(async move {
        let (mut closing, mut off) = (closing, off);
        tokio::select! {
            _ = closing.wait_for(|closing| *closing) => {}
            () = turned_off(&mut off) => {}
            () = tx.closed() => return,
        }
        let _ = tx.send(true);
    });
    rx
}

#[cfg(test)]
#[path = "carried_tests.rs"]
mod tests;
