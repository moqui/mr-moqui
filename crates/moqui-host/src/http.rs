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

//! Public HTTP and HTTPS listeners. Each connection is served by hyper with axum's router, inside the `webapp_*`
//! limits of [`ListenLimits`]. The HTTPS certificates are in [`crate::tls`]. Screen and entity work runs on the request pool.

use std::collections::BTreeMap;
use std::future::Future;
use std::net::{IpAddr, SocketAddr};
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::mpsc::Sender;
use std::sync::Arc;
use std::time::Duration;

use axum::extract::{ConnectInfo, Request, State};
use axum::middleware::Next;
use axum::response::Response;
use axum::routing::get;
use axum::Router;
use moqui_core::context::ExecutionContextFactory;
use moqui_core::transaction::PoolStats;
use moqui_core::web::{WebRequest, WebResponse};
use moqui_lib::error::Error;
use tokio::net::TcpListener;

use crate::guard::{setting, Event, Guard, GuardConf};
use crate::notws;
use carried::Carried;

pub(crate) mod admission;
// the switches of the services carried on the web listeners, read on each request of their routes
// (plans/archive/Runtime-Config.md §3.8)
pub(crate) mod carried;
// each connection's listener and its closing signal, which long-lived handlers end on (plans/archive/Runtime-Config.md §8.3)
mod closing;
// the web listeners' context and loops, which the listener registry starts and stops (plans/archive/Runtime-Config.md §8.1)
#[cfg(any(feature = "postgres", feature = "mysql"))]
mod listening;
mod serve;
mod stream;
pub(crate) mod test_peer;
pub(crate) mod upload;

pub(crate) use closing::{Closing, Grace, OnListener, StopSignal};
#[cfg(any(feature = "postgres", feature = "mysql"))]
pub(crate) use listening::{AddressHold, GrpcNames, ServeTask, WebContext};
#[cfg(feature = "edge")]
pub(crate) use serve::h2_request_form;
pub(crate) use serve::{http1_builder, run_connection, Activity, Http, Listening, Serving};
// the gRPC listener's connections end with its stop's grace as the web listeners' do
pub(crate) use serve::{DownServe, Forward, Peer, WebApp};
#[cfg(feature = "grpc")]
pub(crate) use serve::{InFlight, WriteStall};
pub(crate) use upload::read_to_spool;
use upload::{read_multipart, upload_has_user};
// the edge link's down connection and its tunnels use these, and the tests
#[cfg_attr(not(feature = "edge"), allow(unused_imports))]
pub(crate) use serve::{serve_request, serve_tunneled, ExtendedConnect, FromNode};

pub(crate) struct HttpState {
    pub factory: Arc<ExecutionContextFactory>,
    pub shutdown: tokio::sync::watch::Receiver<bool>,
    pub limits: ListenLimits,
    pub guard: Arc<Guard>,
    /// The uploads arriving now (SEC-RTE-91).
    pub uploads: Arc<upload::Uploads>,
}

/// The client of a request: the socket peer, or the address a trusted proxy in front names
/// (`moqui_core::web::address`).
#[derive(Clone, Copy, Debug)]
pub(crate) struct ClientAddr(pub IpAddr);

/// Bounds on the public listeners, from `web-protection`'s `connections` and `requests` in the `webroot` webapp, each
/// with its `webapp_*` property as the default. Timeouts are whole seconds, and `0` turns one off. These apply whether
/// or not the per-client parts of [`Guard`] are on.
#[derive(Clone, Copy, Debug)]
pub(crate) struct ListenLimits {
    /// `header-timeout` (`webapp-list/webapp[webroot]/web-protection/connections@header-timeout`), default 30: a client sends its whole request head in this time.
    /// A kept-alive connection that sends nothing for as long is closed too.
    pub header: Option<Duration>,
    /// `body-timeout` (`webapp-list/webapp[webroot]/web-protection/requests@body-timeout`), default 60: the whole request body arrives in this time, or the answer
    /// is 408. Not for a `multipart/form-data` upload, which is read as it arrives.
    pub body: Option<Duration>,
    /// `upload-idle-timeout` (`webapp-list/webapp[webroot]/web-protection/requests@upload-idle-timeout`), default 60: an upload that sends nothing for this long
    /// is cut off with 408.
    pub upload_idle: Option<Duration>,
    /// `upload-min-rate` (`webapp-list/webapp[webroot]/web-protection/requests@upload-min-rate`), default 1024: once
    /// `body-timeout` has passed, an upload that averaged fewer bytes a second is cut off with 408 (SEC-RTE-91); 0 for
    /// none.
    pub upload_min_rate: u64,
    /// `max-uploads` (`webapp-list/webapp[webroot]/web-protection/requests@max-uploads`), default 1024: the uploads
    /// arriving at once; another is answered 503 (SEC-RTE-91).
    pub max_uploads: usize,
    /// `max-uploads-per-client` (`webapp-list/webapp[webroot]/web-protection/requests@max-uploads-per-client`), default
    /// 16: the uploads one client (an IPv6 one by its /64) has arriving at once, whether or not web protection's
    /// per-client parts are on; another is answered 503 (SEC-RTE-91).
    pub max_uploads_per_client: usize,
    /// `request-timeout` (`webapp-list/webapp[webroot]/web-protection/requests@request-timeout`), default 300: from the request head to the response head, or the
    /// answer is 504. The sockets (`/notws`, `/termws`, `/agentws`, `/assist/live`) are exempt, and a response body, such as a long download, is sent after it.
    pub request: Option<Duration>,
    /// `max` (`webapp-list/webapp[webroot]/web-protection/connections@max`), default 4096: connections served at once, HTTP, HTTPS and the gRPC listener's together, upgraded
    /// WebSockets included until they close. Past it the listeners stop accepting until one closes.
    pub connections: usize,
    /// `shutdown-timeout` (`webapp-list/webapp[webroot]/web-protection/connections@shutdown-timeout`), default 30: after a stop, how long open connections may take to
    /// finish before the listener stops without them.
    pub shutdown: Option<Duration>,
    /// `max-uri-length`, default 8192: a longer path and query is answered 414.
    pub max_uri: usize,
    /// `max-header-bytes`, default 64 KiB (at least 8 KiB): a longer request head is answered 431.
    pub max_header_bytes: usize,
    /// `max-headers`, default 100: a request head with more header fields is answered 431.
    pub max_headers: usize,
    /// `http2-max-streams` (`webapp-list/webapp[webroot]/web-protection/connections@http2-max-streams`), default 100: the requests one HTTP/2 connection may have
    /// open at once.
    pub http2_max_streams: u32,
    /// `write-timeout` (`webapp-list/webapp[webroot]/web-protection/connections@write-timeout`), default 60: a write to a client that takes nothing for this long fails
    /// and the connection closes, a WebSocket's too; `TCP_USER_TIMEOUT` is set to it where the platform has it.
    pub write: Option<Duration>,
}

/// The smallest read buffer hyper takes.
const MIN_HEADER_BYTES: usize = 8 * 1024;

impl ListenLimits {
    /// From `web-protection` (`None` for the properties and defaults alone).
    pub(crate) fn from_node(node: Option<&moqui_lib::node::MNode>) -> Self {
        let seconds = |child: &str, name: &str, default: u64| {
            let seconds = setting(node, child, name).parse::<u64>().unwrap_or(default);
            (seconds > 0).then(|| Duration::from_secs(seconds))
        };
        let count = |child: &str, name: &str, default: usize| {
            setting(node, child, name)
                .parse::<usize>()
                .ok()
                .filter(|count| *count > 0)
                .unwrap_or(default)
        };
        Self {
            header: seconds("connections", "header-timeout", 30),
            body: seconds("requests", "body-timeout", 60),
            upload_idle: seconds("requests", "upload-idle-timeout", 60),
            upload_min_rate: setting(node, "requests", "upload-min-rate")
                .parse::<u64>()
                .unwrap_or(1024),
            max_uploads: count("requests", "max-uploads", 1024),
            max_uploads_per_client: count("requests", "max-uploads-per-client", 16),
            request: seconds("requests", "request-timeout", 300),
            connections: count("connections", "max", 4096),
            shutdown: seconds("connections", "shutdown-timeout", 30),
            max_uri: count("requests", "max-uri-length", 8192),
            max_header_bytes: count("requests", "max-header-bytes", 64 * 1024).max(MIN_HEADER_BYTES),
            max_headers: count("requests", "max-headers", 100),
            http2_max_streams: u32::try_from(count("connections", "http2-max-streams", 100)).unwrap_or(u32::MAX),
            write: seconds("connections", "write-timeout", 60),
        }
    }

    /// The defaults, for tests.
    #[cfg(test)]
    pub(crate) fn defaults() -> Self {
        Self {
            header: None,
            body: None,
            upload_idle: None,
            upload_min_rate: 0,
            max_uploads: 1024,
            max_uploads_per_client: 16,
            request: None,
            connections: 4096,
            shutdown: None,
            max_uri: 8192,
            max_header_bytes: 64 * 1024,
            max_headers: 100,
            http2_max_streams: 100,
            write: None,
        }
    }
}

/// The listener limits and the web protection, from the factory's conf.
fn protection(factory: &ExecutionContextFactory) -> (ListenLimits, Guard) {
    let node = crate::guard::protection_node(&factory.conf_text());
    let addressing = factory.extension(moqui_core::web::address::ClientAddressing::of_factory);
    let limits = ListenLimits::from_node(node.as_ref());
    let guard = Guard::new(GuardConf::from_node(node.as_ref(), addressing));
    (limits, guard)
}

/// The startup report's HTTPS line while the listener of a node with no certificate stands by (`crate::acme`).
pub(crate) const STANDBY: &str =
    "standing by: no certificate in runtime/cert; it starts when a name is set up with ACME or a certificate is added";

/// Addresses and handles the test uses after the plain HTTP listener binds.
pub(crate) struct ListenReport {
    pub http: SocketAddr,
    pub https: Option<SocketAddr>,
    pub factory: Arc<ExecutionContextFactory>,
    pub posts: Arc<std::sync::Mutex<Vec<String>>>,
    pub in_process: crate::in_process::InProcess,
}

/// Marks a request that arrived over this process's own TLS listener.
#[derive(Clone, Copy)]
pub(crate) struct TlsConnection;

/// The request is HTTPS: the listener is TLS, or a trusted proxy sent `X-Forwarded-Proto: https`.
#[derive(Clone, Copy)]
pub(crate) struct HttpsRequest;

/// Session, visitor, and username copied from [`moqui_core::web::HttpLogIdentity`] onto the axum response.
#[derive(Clone, Default)]
struct LoggedIdentity {
    attributes: moqui_core::entity::document::Document,
    user_id: Option<String>,
    visit_id: Option<String>,
    session: Option<String>,
    visitor_id: Option<String>,
}

#[derive(Clone)]
struct RequestTelemetry {
    telemetry: Arc<moqui_core::telemetry::Telemetry>,
    /// The token routes and token paths of the conf now, whose tokens the request log leaves out.
    token_routes: TokenRoutes,
    /// Whether the conf now keeps every query value in a span (`<telemetry query-values="all">`), not only
    /// [`KEPT_QUERY_VALUES`] (SEC-TLS-18).
    all_query_values: Arc<dyn Fn() -> bool + Send + Sync>,
    /// Whether a span keeps no IP address (`logging@client-address` false).
    hide_addresses: fn() -> bool,
}

type TokenRoutes = Arc<dyn Fn() -> Arc<moqui_core::screen::token_route::Redaction> + Send + Sync>;

/// Build the web app once, start the web listeners through the listener registry (HTTP, HTTPS or its standby, gRPC:
/// the web pass, plans/archive/Runtime-Config.md §3.1), publish the local addresses, and serve until `stop` is dropped or a
/// ctrl-c arrives; then stop the web listeners on a blocking thread. With no web bind nothing listens, and the app is
/// reached in process only ([`crate::in_process::InProcess`], which every server has); `http` is then reported as
/// port 0. `tls` is the HTTPS listener's TLS material, built whenever there is a web bind so HTTPS can be turned on
/// while the server runs; `termination` the signal streams the caller registered before it said it serves.
#[cfg(any(feature = "postgres", feature = "mysql"))]
#[allow(clippy::too_many_arguments)]
pub(crate) async fn listen(
    factory: Arc<ExecutionContextFactory>,
    tls: Option<crate::tls::Material>,
    posts: Arc<std::sync::Mutex<Vec<String>>>,
    listeners: crate::listeners::Registry,
    stop: tokio::sync::oneshot::Receiver<()>,
    termination: Termination,
    ready: Sender<Result<ListenReport, String>>,
) -> Result<(), Error> {
    // the keys of the certificates set up with ACME, held in memory from their rows, before anything below reads the
    // certificates: a node whose only certificate came from ACME starts with it, as one with its key in a file does
    crate::acme::load(&factory, tls.as_ref().map(|material| Arc::clone(&material.certs))).await;
    // the certificates are an edge node's link's only when HTTPS serves one at boot that is not the self-signed one:
    // with HTTPS off, or with no certificate to pair with (the self-signed one does not count), the node takes no links
    // until a restart; its listener, turned on, serving the self-signed certificate or waiting for ACME, answers the
    // web and ACME's challenges alone, and the link is never given the self-signed one (plans/archive/Runtime-Config.md §3.3)
    let https_at_boot = moqui_core::context::conf_env::switch_on(
        &factory
            .conf_value(moqui_core::listeners::HTTPS_SWITCH.enabled)
            .map(|found| found.value)
            .unwrap_or_default(),
    );
    let certs = tls
        .as_ref()
        .filter(|material| https_at_boot && material.certs.serves() == crate::tls::Serves::Certificates)
        .map(|material| material.certs.without_self_signed());
    let cert_store = tls.as_ref().map(|material| Arc::clone(&material.certs));
    #[cfg(feature = "grpc")]
    let grpc_tls = tls.as_ref().map(|material| Arc::clone(&material.grpc_config));
    let tls_config = tls.as_ref().map(|material| Arc::clone(&material.config));
    let (shutdown_tx, shutdown_rx) = tokio::sync::watch::channel(false);
    let (limits, guard) = protection(&factory);
    let guard = Arc::new(guard);
    guard.log_start(&factory);
    // the SSH server asks the same guard: a banned client is refused at accept, its sign-ins counted (§3.9)
    crate::guard::publish(&factory, &guard);
    // its bans told to and taken from the cluster and the edge links, and its view in the System app (plans/archive/Edge-Node2.md §4.3)
    crate::guard_share::install(&factory, &guard);
    // a conf reload that changes the webapp's web-protection rules gives the guard the new ones; the listener limits
    // (`connections`, `requests`) wait for a restart (plans/archive/Component-Deploy.md)
    let reloaded = Arc::downgrade(&guard);
    moqui_core::context::conf_reload::on_apply(
        &factory,
        moqui_core::context::conf_schema::Group::WebProtection,
        move |factory| {
            if let Some(guard) = reloaded.upgrade() {
                let node = crate::guard::protection_node(&factory.conf_text());
                let addressing = factory.extension(moqui_core::web::address::ClientAddressing::of_factory);
                guard.replace_conf(GuardConf::from_node(node.as_ref(), addressing));
                tracing::info!("Web protection rules replaced after a conf reload");
            }
        },
    );
    #[cfg(unix)]
    reload_conf_on_hangup(&factory, shutdown_rx.clone());
    crate::monitor::register_guard_gauges(&factory, &guard);
    tokio::spawn(sweep(Arc::clone(&guard), shutdown_rx.clone()));
    crate::notws::watch::start(&factory, shutdown_rx.clone());
    tokio::spawn(sample_load(
        Arc::clone(&factory),
        Arc::clone(&guard),
        shutdown_rx.clone(),
    ));
    // the certificates of the names set up with ACME, written by each member, and the late bind's signal, from now on
    // (the first sync was `acme::load`'s above)
    crate::acme::start(&factory, shutdown_rx.clone());
    // the state every route is served with, made before the routes: a switched one hands a request it does not serve to
    // the screens with it
    let state = Arc::new(HttpState {
        factory: Arc::clone(&factory),
        shutdown: shutdown_rx.clone(),
        limits,
        guard: Arc::clone(&guard),
        uploads: Arc::default(),
    });
    // the services carried on these listeners are mounted always and read their switches on each request; a switch
    // turned off ends what its routes hold open (plans/archive/Runtime-Config.md §3.8)
    carried::install(&factory);
    // what the notification socket carries (co-editing, sheets, calls), made whether or not its switch is on now, so a
    // socket turned on while the server runs carries it too
    notws::collab::install(&factory, shutdown_rx.clone());
    notws::calc::install(&factory, shutdown_rx.clone());
    notws::rtc::install(&factory, shutdown_rx.clone());
    // Text responses are compressed when the client accepts gzip (`Compressible`).
    let app = Router::new()
        .route("/health", get(health))
        .route("/metrics", get(metrics))
        // the document that holds the frames of an e-book's pages
        .route("/bookFrame", get(crate::book_frame::frame));
    // The notification socket and a call guest's socket (the /call/<token> page; notws/rtc.rs, the rtc feature), while
    // the webapp's `/notws` endpoint is on; the html and qvt clients connect while the property `carried` sets is.
    let app = app.merge(carried::gated(
        &state,
        Carried::Notws,
        notws::rtc::guest_route(Router::new()).route("/notws", get(notws::upgrade).connect(notws::upgrade)),
    ));
    // The browser terminal, while the `/termws` endpoint is on; the account menu offers it while its property is set.
    #[cfg(feature = "tui")]
    let app = app.merge(carried::gated(
        &state,
        Carried::Termws,
        Router::new().route("/termws", get(crate::termws::upgrade).connect(crate::termws::upgrade)),
    ));
    // The Agent Code socket and its descriptor, while the `/agentws` endpoint is on (agentws.rs: on a dev instance by
    // default).
    #[cfg(feature = "code")]
    let app = app.merge(carried::gated(
        &state,
        Carried::Agentws,
        Router::new()
            .route(
                "/agentws",
                get(crate::agentws::upgrade).connect(crate::agentws::upgrade),
            )
            .route("/.well-known/moqui/agent-code", get(crate::agentws::descriptor)),
    ));
    // git over HTTP and Git LFS, while git-server@http-enabled is on
    #[cfg(feature = "git")]
    let app = app.merge(carried::gated(
        &state,
        Carried::GitHttp,
        Router::new().route("/git/{*rest}", axum::routing::any(crate::git_http::handle)),
    ));
    // the runner REST of the CI engine (docs/interfaces/Pipelines.md): tokens, no session, while git-ci@runner-enabled
    // is on
    #[cfg(feature = "git")]
    let app = app.merge(carried::gated(
        &state,
        Carried::CiRunner,
        Router::new().route("/ci/runner/{*rest}", axum::routing::any(crate::git_http::handle_runner)),
    ));
    // the event stream of an agent run and its catch-up (the Assist drawer), and the A2A, MCP and gateway routes, each
    // behind its switch
    #[cfg(feature = "llm")]
    let app = crate::llm::routes(app, &state);
    // the DAV server (CalDAV, CardDAV, WebDAV over drives), with the well-known addresses clients look for, while
    // dav-server@enabled is on
    let app = app.merge(carried::gated(
        &state,
        Carried::Dav,
        Router::new()
            .route("/dav", axum::routing::any(crate::dav_http::handle))
            .route("/dav/", axum::routing::any(crate::dav_http::handle))
            .route("/dav/{*rest}", axum::routing::any(crate::dav_http::handle))
            .route("/.well-known/caldav", axum::routing::any(crate::dav_http::handle))
            .route("/.well-known/carddav", axum::routing::any(crate::dav_http::handle)),
    ));
    // the OTLP/HTTP receiver, while telemetry/receiver@enabled is on
    #[cfg(feature = "telemetry")]
    let app = app.merge(carried::gated(
        &state,
        Carried::Otlp,
        crate::monitor::routes(Router::new()),
    ));
    // the chat bridges' webhooks and the files of their messages (src/channels.rs), while channels@webhooks-enabled is on
    let app = app.merge(carried::gated(
        &state,
        Carried::Webhooks,
        crate::channels::routes(Router::new()),
    ));
    // XMPP over WebSocket and its file uploads, mounted whatever the XMPP server does: they answer 404 while it is off,
    // and serve it once it is turned on (plans/archive/Runtime-Config.md RC8); the WebSocket while its switch is on too (RC9)
    #[cfg(feature = "xmpp")]
    let app = crate::xmpp::routes(app, &state);
    // a host whose root screen refuses the framework's routes (root-screen framework-routes="refuse", a site of its
    // own, plans/archive/Edge-Node2.md §4.2) gets none of the routes above but git, LFS and the CI runner REST; the screens'
    // fallback decides the rest
    let app = app.route_layer(axum::middleware::from_fn_with_state(
        Arc::clone(&factory),
        refuse_on_site_host,
    ));
    let app = app.fallback(dispatch_screen);
    // the members of a cluster share the session cookie key, so with one ratio they keep the same traces
    if let Ok(key) = moqui_core::user::derived_cookie_key("moqui trace sampling v1") {
        moqui_core::telemetry::share_sampling_key(&key);
    }
    // Every request owns its SERVER span across the asynchronous response.
    let request_telemetry = RequestTelemetry {
        telemetry: moqui_core::telemetry::for_factory(&factory),
        token_routes: {
            let factory = Arc::clone(&factory);
            Arc::new(move || moqui_core::screen::token_route::redaction(&factory))
        },
        hide_addresses: crate::logging::addresses_hidden,
        all_query_values: {
            let factory = Arc::clone(&factory);
            Arc::new(move || factory.conf_setting("telemetry", "query-values") == "all")
        },
    };
    // an app older than the server takes (client-pages@oldest-client), before every route and socket; a request forwarded
    // from an edge node is for the node behind it to judge
    let app = app.layer(axum::middleware::from_fn_with_state(
        {
            let factory = Arc::clone(&factory);
            Arc::new(move || moqui_core::context::conf_env::setting_on(&factory, crate::oldest_client::SETTING))
                as crate::oldest_client::Setting
        },
        crate::oldest_client::refuse_older,
    ));
    // inside the request log: on an edge node, a terminate host's request goes down its node's link here
    let app = app.layer(axum::middleware::from_fn(edge_forward));
    let app = app.layer(axum::middleware::from_fn_with_state(request_telemetry, log_http));
    #[cfg(feature = "grpc")]
    let grpc_factory = Arc::clone(&factory);
    let link_factory = Arc::clone(&factory);
    let app = app
        .layer(tower_http::compression::CompressionLayer::new().compress_when(Compressible))
        .with_state(state);
    let otlp = {
        let factory = Arc::clone(&link_factory);
        let switches = carried::switches(&link_factory);
        move |host: &str, grpc: bool| {
            let which = if grpc { Carried::OtlpGrpc } else { Carried::Otlp };
            which.built()
                && switches.serves(&factory, which)
                && !moqui_core::screen::info::host_refuses_framework_routes(&factory, host)
        }
    };
    let web = WebApp {
        otlp: Some(Arc::new(otlp)),
        allowed_hosts: serve::allowed_hosts_property(),
        security_headers: Some(security_headers(&factory)),
        ..WebApp::new(app, limits, Arc::clone(&guard))
    };
    // git at a page's URL on a public-site host (docs/interfaces/Git-Hosting.md, Clone URLs)
    #[cfg(feature = "git")]
    let web = {
        let factory = Arc::clone(&link_factory);
        WebApp {
            site_host: Some(Arc::new(move |host: &str| {
                moqui_core::screen::is_public_site_host(&factory, host)
            })),
            ..web
        }
    };
    // the edge link (plans/archive/Edge-Node.md §5.1, §5.3): on an edge node the HTTPS listener's hand-off and the terminate
    // hosts' forward, and on a paired local node its dialer, whose down connection serves this app
    let down = DownServe {
        app: web.clone(),
        tls: tls_config.clone(),
        shutdown: shutdown_rx.clone(),
    };
    let started = crate::edge_link::start(&link_factory, certs, shutdown_rx.clone(), down);
    // the apps' LAN path (plans/archive/Chat-Mesh.md §4.8): the link key's certificate for moqui-lan/1, the pin and addresses of
    // the client config, and the DNS-SD responder
    #[cfg(feature = "lan")]
    crate::lan::start(
        &link_factory,
        tls.as_ref().map(|material| Arc::clone(&material.lan)),
        https_at_boot,
        shutdown_rx.clone(),
    );
    let web = WebApp {
        edge: started.front,
        ..web
    };
    // gRPC on the HTTPS listener over HTTP/2 whenever HTTPS can serve (it may be turned on later): the OTLP receiver's
    // services, which answer as for no such service while its switches are off (plans/archive/Runtime-Config.md §3.8), and the
    // PASS authority's while its switch was on at the start; its row names those that are on as it starts
    #[cfg(feature = "grpc")]
    let web_grpc =
        (tls_config.is_some() && crate::tls::http2_enabled()).then(|| crate::grpc_listen::web_routes(&grpc_factory));
    #[cfg(feature = "grpc")]
    let https_grpc: Option<GrpcNames> = web_grpc.as_ref().map(|_| {
        let factory = Arc::clone(&grpc_factory);
        Arc::new(move || crate::grpc_listen::web_names(&factory)) as GrpcNames
    });
    #[cfg(not(feature = "grpc"))]
    let https_grpc: Option<GrpcNames> = None;
    // a gRPC call reaches the services only while one is on, read for each call; while none is, it goes through the web
    // protection to the screens' 404 as any request does
    #[cfg(feature = "grpc")]
    let grpc_serves: Option<serve::GrpcServes> = web_grpc.as_ref().map(|_| {
        let factory = Arc::clone(&grpc_factory);
        let switches = carried::switches(&grpc_factory);
        let pass = crate::pass_authority::direct_enabled();
        Arc::new(move || pass || switches.serves(&factory, Carried::OtlpGrpc)) as serve::GrpcServes
    });
    // a host whose root screen refuses the framework's routes gets no gRPC service either (plans/archive/Edge-Node2.md §4.2)
    #[cfg(feature = "grpc")]
    let web = {
        let factory = Arc::clone(&grpc_factory);
        WebApp {
            grpc: web_grpc,
            grpc_serves,
            refusing_host: Some(Arc::new(move |host: &str| {
                moqui_core::screen::info::host_refuses_framework_routes(&factory, host)
            })),
            ..web
        }
    };
    let edge = started.acceptor;
    #[cfg(feature = "edge")]
    let edge_tunnels = started.tunnels;
    // the manager link (plans/archive/Vault-Instances.md §4.4): on a manager the hand-off of moqui-manage/1, which an edge node's
    // listener does not take; on a managed instance its dialer, unless its sealed gate started it
    let manage = crate::manage_link::start(&link_factory, shutdown_rx.clone(), edge.is_some()).acceptor;
    let in_process =
        crate::in_process::InProcess::new(web.clone(), tokio::runtime::Handle::current(), shutdown_rx.clone());
    #[cfg(all(feature = "devtools", feature = "tui", unix))]
    crate::term::socket::install(&link_factory, &in_process);
    // the web listeners' context, then the web pass: each binds and serves (HTTP, HTTPS, also while ACME wants it with
    // no certificate yet, gRPC) and records its startup report row; one that fails to bind is a Failed row, and the
    // start goes on (plans/archive/Runtime-Config.md §6)
    let tls = tls_config.map(|config| Tls {
        acceptor: tokio_rustls::TlsAcceptor::from(config),
        edge: edge.clone(),
        manage: manage.clone(),
        factory: Arc::downgrade(&link_factory),
    });
    // the loops bind in the web pass but take connections only once this turns true, where they started before the
    // registry (after the startup report, READY and the shutdown task)
    let (go_tx, go) = tokio::sync::watch::channel(false);
    listeners.install_web(WebContext {
        handle: tokio::runtime::Handle::current(),
        web: web.clone(),
        permits: Arc::new(tokio::sync::Semaphore::new(limits.connections)),
        tls,
        certs: cert_store.clone(),
        https_grpc,
        shutdown: shutdown_rx.clone(),
        go,
        held: AddressHold::default(),
        #[cfg(feature = "grpc")]
        guard: Arc::clone(&guard),
        #[cfg(feature = "grpc")]
        grpc_tls,
        #[cfg(feature = "edge")]
        edge_tunnels,
    });
    let pass = {
        let listeners = listeners.clone();
        tokio::task::spawn_blocking(move || {
            listeners.run(
                crate::listeners::Scope::Stage(crate::listeners::Stage::Web),
                moqui_core::listeners::Cause::Boot,
            )
        })
        .await
    };
    let failed = match pass {
        Ok(Ok(_)) => None,
        Ok(Err(err)) => Some(err),
        Err(err) => Some(Error::new(format!("the web listeners' start did not finish: {err}"))),
    };
    if let Some(err) = failed {
        // the start fails: what was set up above goes as a stop takes it (the loops' stop, the edge link, the app held
        // in process, which hold the factory), and a web listener still running is stopped
        let _ = ready.send(Err(err.to_string()));
        let _ = shutdown_tx.send(true);
        drop(shutdown_tx);
        drop(go_tx);
        let wait = process_stop_wait(&limits);
        if let Err(stop) =
            tokio::task::spawn_blocking(move || listeners.stop(crate::listeners::StopPhase::Web, wait)).await
        {
            tracing::error!("The web listeners' stop did not finish: {stop}");
        }
        crate::edge_link::stopped(&link_factory);
        in_process.stop();
        stop_builtin_engine().await;
        return Err(err);
    }
    let address = listeners
        .address(crate::listeners::HTTP)
        .unwrap_or_else(|| SocketAddr::from((std::net::Ipv4Addr::LOCALHOST, 0)));
    let https_address = listeners.address(crate::listeners::HTTPS);
    // the services and the conf reach the listeners through the factory from now on (plans/archive/Runtime-Config.md §3.6)
    crate::listeners::control::install_control(&link_factory, &listeners);
    // HTTPS with no certificate binds while ACME wants it, and serves once one is there; the self-signed one gives way to
    // a certificate of its own: each change is a pass
    if let Some(certs) = cert_store {
        tokio::spawn(watch_https_signals(
            listeners.clone(),
            crate::acme::Acme::of(&link_factory),
            certs,
            shutdown_rx.clone(),
        ));
    }
    // ready once the routes and the edge link have read what they need of the properties: a test may set others for a
    // second server as soon as this one is ready
    let _ = ready.send(Ok(ListenReport {
        http: address,
        https: https_address,
        factory: Arc::clone(&link_factory),
        posts,
        in_process: in_process.clone(),
    }));
    // each carried service's routes are mounted whatever its switch says, and answer while it is on
    crate::startup_report::log(
        &link_factory,
        &format!(
            "/health, /metrics, /dav, /notws, {}{}the webapp's servlets",
            if cfg!(feature = "tui") { "/termws, " } else { "" },
            if cfg!(feature = "git") { "/git, " } else { "" },
        ),
        true,
    );
    // systemd Type=notify, and a Podman quadlet with Notify=true, wait until this datagram.
    // NOTIFY_SOCKET unset means a normal start: nothing is sent.
    crate::systemd_notify::notify("READY=1");
    moqui_core::devtools::restart::set_shutdown(|| RESTART.notify_one());
    let signal = tokio::spawn(shutdown(stop, shutdown_tx, termination));
    let _ = go_tx.send(true);
    // The web loops end when the watch turns true, which `shutdown` sets after a stop, Ctrl-C, or SIGTERM; each then
    // lets its connections finish for up to `limits.shutdown`. They are waited for and dropped on a blocking thread,
    // never this async one.
    let mut stopped = shutdown_rx.clone();
    let _ = stopped.wait_for(|stopped| *stopped).await;
    let wait = process_stop_wait(&limits);
    let stopping = tokio::task::spawn_blocking(move || listeners.stop(crate::listeners::StopPhase::Web, wait)).await;
    if let Err(err) = stopping {
        tracing::error!("The web listeners' stop did not finish: {err}");
    }
    // the app held for the edge link's down connections, and for the host in process, holds the factory
    crate::edge_link::stopped(&link_factory);
    in_process.stop();
    stop_builtin_engine().await;
    let _ = signal.await;
    Ok(())
}

/// The built-in engine's sessions closed and their threads waited for, so none is on a GPU when the process exits
/// (plans/archive/ML-Burn-Engine.md §7); a bounded wait, on a blocking thread.
async fn stop_builtin_engine() {
    #[cfg(feature = "llm")]
    if let Err(err) = tokio::task::spawn_blocking(moqui_llm::stop).await {
        tracing::error!("The built-in engine's stop did not finish: {err}");
    }
}

/// How often the HTTPS listener's certificates are looked at for a first one added or the last one gone, as the
/// listener's own lookups read the directory again ([`crate::tls`]).
#[cfg(any(feature = "postgres", feature = "mysql"))]
const CERTIFICATE_CHECK: Duration = Duration::from_secs(5);

/// Ask `listeners` for a pass when ACME starts or stops wanting the HTTPS listener (`Signal("ACME")`), or when what
/// `certs` serves changes (`Signal("certificate")`: its first certificate or its last, the self-signed one or one of
/// its own), until the process stops: what HTTPS wants changes with them (plans/archive/Runtime-Config.md §3.3, §8.3). Nobody
/// waits for those passes; each records its rows.
#[cfg(any(feature = "postgres", feature = "mysql"))]
async fn watch_https_signals(
    listeners: crate::listeners::Registry,
    acme: Arc<crate::acme::Acme>,
    certs: Arc<crate::tls::CertStore>,
    mut stopped: tokio::sync::watch::Receiver<bool>,
) {
    use moqui_core::listeners::{Cause, ReconcileRequest};
    let ask = |signal: &'static str| {
        drop(listeners.request(ReconcileRequest::new(Cause::Signal(signal)), Duration::ZERO));
    };
    let mut wanted = acme.wanted();
    let serves = |certs: Arc<crate::tls::CertStore>| async move {
        // the store reads its directory again when its listing is old: not on the runtime's threads
        tokio::task::spawn_blocking(move || certs.serves()).await.ok()
    };
    let mut served = serves(Arc::clone(&certs)).await;
    // its own timer, which an ACME change does not start again
    let mut look_again = tokio::time::interval(CERTIFICATE_CHECK);
    look_again.set_missed_tick_behavior(tokio::time::MissedTickBehavior::Delay);
    look_again.tick().await;
    while !*stopped.borrow() {
        // no watch's borrow is held across an await: it is not Send
        let look = tokio::select! {
            changed = stopped.changed() => {
                if changed.is_err() {
                    return;
                }
                false
            }
            changed = wanted.changed() => {
                if changed.is_err() {
                    return;
                }
                ask("ACME");
                false
            }
            _ = look_again.tick() => true,
        };
        if look {
            let now = serves(Arc::clone(&certs)).await;
            if now.is_some() && now != served {
                served = now;
                ask("certificate");
            }
        }
    }
}

/// How long the registry waits for each phase of the process stop: `web-protection/connections@shutdown-timeout`, which
/// each web loop gives its connections, and [`STOP_MARGIN`]; with no timeout (0), as long as they take.
#[cfg(any(feature = "postgres", feature = "mysql"))]
pub(crate) fn process_stop_wait(limits: &ListenLimits) -> Duration {
    limits
        .shutdown
        .map_or(Duration::MAX, |timeout| timeout.saturating_add(STOP_MARGIN))
}

/// [`process_stop_wait`] from `factory`'s conf, for the phases after the web listeners'.
#[cfg(any(feature = "postgres", feature = "mysql"))]
pub(crate) fn conf_stop_wait(factory: &ExecutionContextFactory) -> Duration {
    let node = crate::guard::protection_node(&factory.conf_text());
    process_stop_wait(&ListenLimits::from_node(node.as_ref()))
}

/// What a phase of the process stop waits past `shutdown-timeout` for its listeners to report they finished.
#[cfg(any(feature = "postgres", feature = "mysql"))]
const STOP_MARGIN: Duration = Duration::from_secs(5);

/// Drop the idle clients from `guard` every half minute until the listeners stop.
async fn sweep(guard: Arc<Guard>, mut stopped: tokio::sync::watch::Receiver<bool>) {
    loop {
        tokio::select! {
            _ = stopped.wait_for(|stopped| *stopped) => return,
            () = tokio::time::sleep(Duration::from_secs(30)) => guard.sweep(),
        }
    }
}

/// Sample CPU and queue saturation every second to drive adaptive load shedding for the HTTP edge and OTLP receiver.
/// With both shedders off (the default) it reads nothing: the CPU and queue-wait gauges stay where they were, and the
/// first second after one is turned on primes the CPU reading.
async fn sample_load(
    factory: Arc<ExecutionContextFactory>,
    guard: Arc<Guard>,
    mut stopped: tokio::sync::watch::Receiver<bool>,
) {
    let mut cpu = crate::shed::CpuSampler::new();
    loop {
        tokio::select! {
            _ = stopped.wait_for(|stopped| *stopped) => return,
            () = tokio::time::sleep(Duration::from_secs(1)) => {
                let receiver_on = crate::monitor::receiver_shedding_on(&factory);
                if !guard.shedding_on() && !receiver_on {
                    cpu.reset();
                    continue;
                }
                let now = std::time::Instant::now();
                let reading = cpu.sample();
                guard.tick_shedder(now, reading);
                if receiver_on {
                    crate::monitor::tick_receiver(&factory, now, reading);
                }
            }
        }
    }
}

/// The HTTPS listener's handshake: its own settings, or on an edge node the link's for a client that offers
/// `moqui-edge/1`, and a passthrough host's connection handed to its link before any handshake (`edge_link`); on a
/// manager, the manager link's for a client that offers `moqui-manage/1` (`manage_link`). A client that offers
/// `acme-tls/1` gets an ACME challenge's answer, or is refused (`crate::acme`).
#[derive(Clone)]
struct Tls {
    acceptor: tokio_rustls::TlsAcceptor,
    edge: Option<Arc<crate::edge_link::Acceptor>>,
    manage: Option<Arc<crate::manage_link::accept::Acceptor>>,
    factory: std::sync::Weak<ExecutionContextFactory>,
}

/// A connection after the HTTPS listener's handshake: the edge link's hand-off or the listener's own, or a manager
/// link's.
enum Accepted {
    Edge(crate::edge_link::Secured),
    Manage(tokio_rustls::server::TlsStream<tokio::net::TcpStream>),
}

impl Tls {
    async fn accept(&self, stream: tokio::net::TcpStream) -> std::io::Result<Accepted> {
        match (&self.edge, &self.manage) {
            (Some(edge), _) => edge.accept(stream, self.acceptor.config()).await.map(Accepted::Edge),
            (None, Some(manage)) => match manage.accept(stream, self.acceptor.config(), &self.factory).await? {
                crate::manage_link::accept::Secured::Http(stream) => {
                    Ok(Accepted::Edge(crate::edge_link::Secured::Http(stream)))
                }
                crate::manage_link::accept::Secured::Link(stream) => Ok(Accepted::Manage(stream)),
            },
            (None, None) => crate::acme::accept(stream, Arc::clone(self.acceptor.config()), &self.factory)
                .await
                .map(|stream| Accepted::Edge(crate::edge_link::Secured::Http(stream))),
        }
    }
}

/// Serve `web` as the listener `name`, telling `listening` its connections and when its port is let go, until `stop`
/// comes, taking one of `permits` for each open connection; then let the port go at once and every open connection
/// finish, as `axum::serve` does, for the grace `stop` gives (plans/archive/Runtime-Config.md §3.1: `limits.shutdown` for the
/// process stop, `LIVE_STOP_GRACE` or none for a live stop), or until it says to end them now; what is still open then
/// is dropped, upgraded sockets included. Each connection is served here rather than by
/// `axum::serve`, which gives hyper no timer, so that `header_read_timeout` takes effect. With `tls` the handshake runs
/// in the connection's own task, so a slow client cannot hold up accepting. The guard admits each connection before
/// its handshake and checks each request before the router. Each request carries `name` and the listener's closing
/// signal ([`OnListener`]), which the handlers of long-lived connections end on.
async fn serve(
    listener: TcpListener,
    tls: Option<Tls>,
    web: WebApp,
    permits: Arc<tokio::sync::Semaphore>,
    name: &'static str,
    listening: Listening,
    stop: StopSignal,
) {
    let StopSignal {
        grace: mut stop,
        now: mut end_now,
    } = stop;
    let limits = web.limits;
    // turns true as the listener stops taking connections: each shuts down gracefully, and its sockets close
    let (closing, closing_rx) = tokio::sync::watch::channel(false);
    // turns true once the grace has passed: what is left of the connections is dropped
    let (ended, ended_rx) = tokio::sync::watch::channel(false);
    let builder = http1_builder(&limits);
    let grace = loop {
        let permit = tokio::select! {
            grace = &mut stop => break grace,
            permit = Arc::clone(&permits).acquire_owned() => permit,
        };
        let Ok(permit) = permit else {
            // the permits are never closed; were they, the listener stops as the process stop has it
            break Grace::of(limits.shutdown);
        };
        let accepted = tokio::select! {
            grace = &mut stop => break grace,
            accepted = listener.accept() => accepted,
        };
        let (stream, remote) = match accepted {
            Ok(pair) => pair,
            Err(err) => {
                if !matches!(
                    err.kind(),
                    std::io::ErrorKind::ConnectionRefused
                        | std::io::ErrorKind::ConnectionAborted
                        | std::io::ErrorKind::ConnectionReset
                ) {
                    // Out of file descriptors, most likely: wait rather than spin.
                    tracing::warn!("http accept failed: {err}");
                    tokio::time::sleep(Duration::from_secs(1)).await;
                }
                continue;
            }
        };
        // a denied or banned client, or one over its connections, is closed before any handshake
        let Some(slot) = web.guard.admit(remote.ip()) else {
            drop(stream);
            continue;
        };
        let _ = stream.set_nodelay(true);
        tune_socket(&stream, limits.write);
        // the hold keeps a watch on `closing` too, so an upgraded socket (which outlives its connection's task) is one
        // the stop's drain waits for, as it waits for a connection (plans/archive/High-Level-Review.md HL-027)
        let hold: serve::ConnectionHold = Box::new((slot, permit, closing_rx.clone(), listening.opened()));
        let serving = Serving {
            remote,
            web: web.clone(),
            builder: builder.clone(),
            closing: closing_rx.clone(),
            exporter: None,
            hold: Some(hold),
            via: moqui_core::web::RequestVia::Direct,
            listener: Some(name),
            ended: Some(ended_rx.clone()),
        };
        tokio::spawn(connection(stream, remote, tls.clone(), limits.header, serving));
    };
    // no new connection: the port is let go at once, not after the drain, and the open connections are told to close
    drop(listener);
    listening.port_freed();
    drop((closing_rx, ended_rx));
    let _ = closing.send(true);
    let drained = async {
        match grace {
            Grace::Upto(limit) => tokio::time::timeout(limit, closing.closed())
                .await
                .is_err()
                .then_some(limit),
            Grace::Unbounded => {
                closing.closed().await;
                None
            }
        }
    };
    let unfinished = tokio::select! {
        unfinished = drained => unfinished,
        () = &mut end_now => (!closing.is_closed()).then_some(Duration::ZERO),
    };
    match unfinished {
        Some(limit) if limit.is_zero() => {
            tracing::info!("The {name} listener's open connections were closed at once");
        }
        Some(limit) => tracing::warn!(
            "{} {name} connections were still open {} seconds after the stop; they are closed",
            listening.connections(),
            limit.as_secs()
        ),
        None => {}
    }
    let _ = ended.send(true);
}

/// One connection the listener accepted: HTTP, or after the HTTPS handshake (bounded by `header`) HTTP, or the edge or
/// manager link's. Its HTTP and its handshake are dropped once the listener's stop has ended its connections; a link
/// ends with the listener's closing, which comes first, and runs what it does as it ends (its registry's rows, the
/// tasks it started) to the end.
async fn connection(
    stream: tokio::net::TcpStream,
    remote: SocketAddr,
    tls: Option<Tls>,
    header: Option<Duration>,
    mut serving: Serving,
) {
    let ended = serving.ended.clone();
    let Some(tls) = tls else {
        until_ended(run_connection(stream, false, Http::One, serving), ended, remote).await;
        return;
    };
    let handshake = async {
        match header {
            Some(limit) => tokio::time::timeout(limit, tls.accept(stream)).await.ok(),
            None => Some(tls.accept(stream).await),
        }
    };
    let Some(secured) = until_ended(handshake, ended.clone(), remote).await else {
        return;
    };
    match secured {
        Some(Ok(Accepted::Manage(stream))) => {
            // a managed instance's link: it ends with the listener's closing, and holds its connection slots until then
            let (hold, closing) = (serving.hold.take(), serving.closing.clone());
            drop(serving);
            if let Some(manage) = &tls.manage {
                manage.serve(stream, remote, closing).await;
            }
            drop(hold);
        }
        Some(Ok(Accepted::Edge(crate::edge_link::Secured::Link(handoff)))) => {
            // a link, or a passthrough tunnel: each ends with the listener's closing, and holds its connection slots
            // until then
            let (hold, closing) = (serving.hold.take(), serving.closing.clone());
            drop(serving);
            if let Some(edge) = &tls.edge {
                edge.serve(handoff, remote, closing).await;
            }
            drop(hold);
        }
        Some(Ok(Accepted::Edge(crate::edge_link::Secured::Http(stream)))) => {
            // the TLS session's exporter, for XMPP channel binding over /xmpp-websocket (RFC 9266)
            #[cfg(feature = "xmpp")]
            let serving = Serving {
                exporter: moqui_xmpp::conn::exporter(stream.get_ref().1).map(Arc::new),
                ..serving
            };
            let http = Http::of(stream.get_ref().1);
            until_ended(run_connection(stream, true, http, serving), ended, remote).await;
        }
        Some(Err(err)) => tracing::debug!("TLS handshake with {remote} failed: {err}"),
        None => tracing::debug!("TLS handshake with {remote} timed out"),
    }
}

/// `run` until it finishes, or until `ended` turns true (the listener's stop has ended its connections), when it is
/// dropped with what it holds of the connection from `remote`: none then.
async fn until_ended<T>(
    run: impl Future<Output = T>,
    ended: Option<tokio::sync::watch::Receiver<bool>>,
    remote: SocketAddr,
) -> Option<T> {
    let Some(mut ended) = ended else {
        return Some(run.await);
    };
    tokio::select! {
        done = run => Some(done),
        _ = ended.wait_for(|ended| *ended) => {
            tracing::debug!("The connection from {remote} was closed: its listener's stop ended its connections");
            None
        }
    }
}

/// TCP keepalive, so a peer that is gone is found while a connection is idle, and `TCP_USER_TIMEOUT` of the write
/// timeout where the platform has it, so data the peer does not acknowledge fails the connection (HL-027).
fn tune_socket(stream: &tokio::net::TcpStream, write: Option<Duration>) {
    let socket = socket2::SockRef::from(stream);
    let _ = socket.set_tcp_keepalive(&socket2::TcpKeepalive::new().with_time(KEEPALIVE_IDLE));
    #[cfg(any(target_os = "android", target_os = "fuchsia", target_os = "linux"))]
    if let Some(limit) = write {
        let _ = socket.set_tcp_user_timeout(Some(limit));
    }
    #[cfg(not(any(target_os = "android", target_os = "fuchsia", target_os = "linux")))]
    let _ = write;
}

/// How long a connection is idle before TCP keepalive probes start.
const KEEPALIVE_IDLE: Duration = Duration::from_secs(60);

/// Ctrl-c or SIGTERM ends the binary gracefully. Failed handlers wait on `stop`, used by embedded servers.
/// The watch tells open notification sockets to close so graceful shutdown can finish. A restart asked for from the
/// app (`moqui_core::devtools::restart`) ends it the same way, and so does the end of stdin when
/// `moqui_stop_on_stdin_close` is true.
async fn shutdown(
    mut stop: tokio::sync::oneshot::Receiver<()>,
    notify: tokio::sync::watch::Sender<bool>,
    mut termination: Termination,
) {
    let restart = tokio::select! {
        _ = &mut stop => false,
        () = termination.recv() => false,
        () = stdin_closed() => false,
        () = RESTART.notified() => true,
    };
    // A restart execs this binary in the same PID, and its READY=1 ends the reload. STOPPING=1 there would leave
    // systemd waiting for an exit that never comes.
    if restart {
        crate::systemd_notify::notify_reloading();
    } else if crate::systemd_notify::sealed_stop() {
        // sealed: the process stays and waits for `moqui operator unseal`, so systemd must not take it as stopping
        crate::systemd_notify::notify("STATUS=sealed");
    } else {
        crate::systemd_notify::notify("STOPPING=1");
    }
    let _ = notify.send(true);
}

/// Woken by a restart request: the listeners shut down as on SIGTERM, then the binary runs again (`crate::serve`).
static RESTART: tokio::sync::Notify = tokio::sync::Notify::const_new();

/// Ends when stdin does, with `moqui_stop_on_stdin_close` true; otherwise never. The desktop app starts its node with
/// stdin a pipe it holds open, so the node stops when the app closes it or ends, however it ends, also on Windows
/// where there is no SIGTERM (plans/archive/Mobile-Desktop.md, configuration 1).
async fn stdin_closed() {
    if moqui_lib::env::get_prop_or_env("moqui_stop_on_stdin_close") != "true" {
        return std::future::pending().await;
    }
    if read_to_end_on_thread(std::io::stdin()).await.is_err() {
        // The reading thread did not start: the node keeps running, and the signals still stop it.
        std::future::pending::<()>().await;
    }
    tracing::info!("stdin closed: stopping (moqui_stop_on_stdin_close)");
}

/// Read `input` to its end on a thread of its own, discarding what it reads; the result is ready at the end, or at a
/// read error. An error when the thread does not start.
fn read_to_end_on_thread(
    mut input: impl std::io::Read + Send + 'static,
) -> impl std::future::Future<Output = Result<(), tokio::sync::oneshot::error::RecvError>> {
    let (ended, end) = tokio::sync::oneshot::channel::<()>();
    let started = std::thread::Builder::new()
        .name("moqui-stdin-watch".to_string())
        .spawn(move || {
            let _ = std::io::copy(&mut input, &mut std::io::sink());
            let _ = ended.send(());
        });
    if let Err(err) = started {
        tracing::error!("could not start the stdin watch: {err}");
    }
    end
}

/// On SIGHUP, reload the conf files (plans/archive/Component-Deploy.md, Phase 1; `systemctl reload moqui`), with the report
/// in the log, until shutdown. Only when stdin is not a terminal: under `./moq run` in a terminal SIGHUP ends the
/// server as before, and a dev instance's file watcher reloads the conf files itself.
#[cfg(unix)]
fn reload_conf_on_hangup(factory: &Arc<ExecutionContextFactory>, mut shutdown: tokio::sync::watch::Receiver<bool>) {
    use std::io::IsTerminal;
    if std::io::stdin().is_terminal() {
        return;
    }
    let mut hangup = match tokio::signal::unix::signal(tokio::signal::unix::SignalKind::hangup()) {
        Ok(hangup) => hangup,
        Err(err) => {
            tracing::warn!("SIGHUP will not reload the conf: {err}");
            return;
        }
    };
    let factory = Arc::downgrade(factory);
    tokio::spawn(async move {
        loop {
            tokio::select! {
                received = hangup.recv() => if received.is_none() { return },
                _ = shutdown.changed() => return,
            }
            let Some(factory) = factory.upgrade() else {
                return;
            };
            // the reload reads the conf files and may build state: off the async threads
            let _ = tokio::task::spawn_blocking(move || reload_conf_logged(&factory)).await;
        }
    });
}

/// Reload the conf files and log what was applied and what waits for a restart.
#[cfg(unix)]
fn reload_conf_logged(factory: &ExecutionContextFactory) {
    use moqui_core::context::conf_reload;
    match conf_reload::apply(factory) {
        Ok(report) => {
            tracing::warn!(
                target: moqui_core::live_settings::AUDIT,
                "SIGHUP: conf reloaded, {} change(s) live, {} waiting for a restart",
                report.applied,
                report.pending_restart
            );
            let pending = report
                .changes
                .iter()
                .filter(|change| change.outcome == conf_reload::Outcome::PendingRestart);
            for change in pending {
                let attribute = change
                    .attribute
                    .as_deref()
                    .map(|name| format!("@{name}"))
                    .unwrap_or_default();
                tracing::warn!(
                    "Conf change waits for a restart: {}{attribute} ({})",
                    change.unit,
                    change.reason
                );
            }
            for problem in &report.problems {
                tracing::error!("Conf reload problem: {problem}");
            }
        }
        Err(err) => tracing::error!("SIGHUP: the conf files do not merge, so the running conf stays: {err}"),
    }
}

/// Ctrl-C and SIGTERM, listened for from the moment this is made, so a signal that comes before the shutdown task
/// first runs is kept rather than lost: the server makes it before it says it serves (`set_serving`). A stream that
/// does not register stays pending, and the other signal and the stop still end the listener.
pub(crate) struct Termination {
    #[cfg(unix)]
    terminate: Option<tokio::signal::unix::Signal>,
    #[cfg(unix)]
    interrupt: Option<tokio::signal::unix::Signal>,
    #[cfg(windows)]
    ctrl_c: Option<tokio::signal::windows::CtrlC>,
}

impl Termination {
    /// Register the signal streams. Call it in a Tokio runtime's context.
    pub(crate) fn listen() -> Self {
        #[cfg(unix)]
        {
            use tokio::signal::unix::{signal, SignalKind};
            crate::echo::signals::answered();
            Self {
                terminate: signal(SignalKind::terminate()).ok(),
                interrupt: signal(SignalKind::interrupt()).ok(),
            }
        }
        #[cfg(windows)]
        {
            Self {
                ctrl_c: tokio::signal::windows::ctrl_c().ok(),
            }
        }
        #[cfg(not(any(unix, windows)))]
        {
            Self {}
        }
    }

    /// The first signal.
    async fn recv(&mut self) {
        #[cfg(unix)]
        {
            let Self { terminate, interrupt } = self;
            let terminate = async {
                match terminate.as_mut() {
                    Some(signal) => {
                        let _ = signal.recv().await;
                    }
                    None => std::future::pending::<()>().await,
                }
            };
            let interrupt = async {
                match interrupt.as_mut() {
                    Some(signal) => {
                        let _ = signal.recv().await;
                    }
                    None => std::future::pending::<()>().await,
                }
            };
            tokio::select! {
                () = terminate => {}
                () = interrupt => {}
            }
        }
        #[cfg(windows)]
        match self.ctrl_c.as_mut() {
            Some(signal) => {
                let _ = signal.recv().await;
            }
            None => std::future::pending::<()>().await,
        }
        #[cfg(not(any(unix, windows)))]
        std::future::pending::<()>().await;
    }
}

async fn health(
    State(state): State<Arc<HttpState>>,
    ConnectInfo(peer): ConnectInfo<SocketAddr>,
    via: Option<axum::Extension<moqui_core::web::RequestVia>>,
    client: Option<axum::Extension<ClientAddr>>,
    headers: axum::http::HeaderMap,
) -> Response {
    if !status_allowed(&state, peer.ip(), client, via, &headers) {
        return plain(404, "not found");
    }
    // A drained instance (the isolate-instance recovery action) is taken out of the load balancer but still serves.
    if moqui_core::drain::is_draining(&state.factory) {
        json(503, "{\"ready\":false,\"draining\":true}")
    } else if readiness(&state.factory) {
        json(200, "{\"ready\":true}")
    } else {
        json(503, "{\"ready\":false}")
    }
}

/// `name value` lines, or Prometheus text for a scrape (`crate::monitor::wants_prometheus`). Both answer only
/// `status-ips` and loopback peers, and a client a proxy names only when it is in `status-ips`, as `/health` does.
async fn metrics(
    State(state): State<Arc<HttpState>>,
    ConnectInfo(peer): ConnectInfo<SocketAddr>,
    via: Option<axum::Extension<moqui_core::web::RequestVia>>,
    client: Option<axum::Extension<ClientAddr>>,
    uri: axum::http::Uri,
    headers: axum::http::HeaderMap,
) -> Response {
    if !status_allowed(&state, peer.ip(), client, via, &headers) {
        return plain(404, "not found");
    }
    let Some(stats) = pool_stats(&state.factory) else {
        return plain(503, "service unavailable");
    };
    let depth = state.factory.request_pool().queue_depth();
    let (statements, statement_ms) = moqui_core::entity::statement_stats();
    let idle = stats.ordinary_idle.saturating_add(stats.reserve_idle);
    let accept = headers.get("accept").and_then(|value| value.to_str().ok());
    if crate::monitor::wants_prometheus(uri.query(), accept) {
        return prometheus_metrics(&state, stats, depth, (statements, statement_ms)).await;
    }
    let mut text = format!(
        "checked_out {}\nparked {}\nwaiting {}\nidle {}\ncheckouts {}\nrequest_queue {}\nstatements {}\nstatement_ms {}\n",
        stats.checked_out, stats.parked, stats.waiting, idle, stats.checkouts, depth, statements, statement_ms
    );
    text.push_str(&state.guard.metrics());
    let shed = state.guard.shed_snapshot();
    text.push_str(&format!(
        "cpu_ewma {:.4}\nrequest_queue_wait_ms_ewma {:.2}\n",
        shed.cpu_ewma, shed.secondary_ewma
    ));
    for (name, value) in crate::monitor::receiver_metrics_values(&state.factory) {
        text.push_str(&format!("{name} {value}\n"));
    }
    text.push_str(&moqui_core::telemetry::client::metrics_text(&state.factory, false));
    let counters = moqui_core::telemetry::for_factory(&state.factory).counters();
    text.push_str(&format!("telemetry_queued_total {}\ntelemetry_exported_total {}\ntelemetry_dropped_total {}\ntelemetry_export_failures_total {}\n", counters.queued, counters.exported, counters.dropped, counters.failed));
    text.push_str(&format!(
        "telemetry_remote_exported_total {}\ntelemetry_remote_dropped_total {}\ntelemetry_remote_failures_total {}\n",
        counters.remote_exported, counters.remote_dropped, counters.remote_failed
    ));
    // With a search read replica: its replay lag (-1 when it cannot be read) and the reads that ran on the primary.
    let factory = Arc::clone(&state.factory);
    let replica = tokio::task::spawn_blocking(move || {
        moqui_core::search::installed(&factory).and_then(|facade| facade.backend().replica_status())
    })
    .await
    .ok()
    .flatten();
    if let Some(replica) = replica {
        let lag = replica.lag_seconds.unwrap_or(-1.0);
        text.push_str(&format!(
            "search_replica_lag_seconds {lag}\nsearch_replica_primary_fallbacks {}\n",
            replica.primary_fallbacks
        ));
    }
    plain(200, &text)
}

/// The SDK's instruments, cumulative, with the host totals no instrument carries.
async fn prometheus_metrics(
    state: &HttpState,
    stats: PoolStats,
    depth: usize,
    (statements, statement_ms): (u64, u64),
) -> Response {
    let telemetry = moqui_core::telemetry::for_factory(&state.factory);
    let counters = telemetry.counters();
    let factory = Arc::clone(&state.factory);
    // Collection runs the gauge callbacks, which read the pool and the process.
    let (sdk, replica) = tokio::task::spawn_blocking(move || {
        let replica = moqui_core::search::installed(&factory).and_then(|facade| facade.backend().replica_status());
        (telemetry.prometheus_text(), replica)
    })
    .await
    .unwrap_or((None, None));
    let idle = stats.ordinary_idle.saturating_add(stats.reserve_idle);
    let mut observed = vec![
        ("moqui_db_pool_checked_out", stats.checked_out as f64),
        ("moqui_db_pool_parked", stats.parked as f64),
        ("moqui_db_pool_waiting", stats.waiting as f64),
        ("moqui_db_pool_idle", idle as f64),
        ("moqui_request_queue_depth", depth as f64),
    ];
    let guard = state.guard.values();
    let guard_names: Vec<String> = guard.iter().map(|(name, _)| format!("moqui_{name}")).collect();
    for (name, (_, value)) in guard_names.iter().zip(guard) {
        observed.push((name.as_str(), value as f64));
    }
    let shed = state.guard.shed_snapshot();
    observed.push(("moqui_cpu_ewma", shed.cpu_ewma));
    observed.push(("moqui_request_queue_wait_ms_ewma", shed.secondary_ewma));
    let receiver = crate::monitor::receiver_metrics_values(&state.factory);
    let receiver_names: Vec<String> = receiver.iter().map(|(name, _)| format!("moqui_{name}")).collect();
    for (name, (_, value)) in receiver_names.iter().zip(receiver) {
        observed.push((name.as_str(), value as f64));
    }
    let totals = [
        ("moqui_db_pool_checkouts_total", stats.checkouts as f64),
        ("moqui_db_statements_total", statements as f64),
        ("moqui_db_statement_milliseconds_total", statement_ms as f64),
        ("moqui_telemetry_queued_total", counters.queued as f64),
        ("moqui_telemetry_exported_total", counters.exported as f64),
        ("moqui_telemetry_dropped_total", counters.dropped as f64),
        ("moqui_telemetry_export_failures_total", counters.failed as f64),
        ("moqui_telemetry_remote_exported_total", counters.remote_exported as f64),
        ("moqui_telemetry_remote_dropped_total", counters.remote_dropped as f64),
        ("moqui_telemetry_remote_failures_total", counters.remote_failed as f64),
    ];
    let mut gauges = Vec::new();
    if let Some(replica) = replica {
        gauges.push(("moqui_search_replica_lag_seconds", replica.lag_seconds.unwrap_or(-1.0)));
        gauges.push((
            "moqui_search_replica_primary_fallbacks",
            replica.primary_fallbacks as f64,
        ));
    }
    let mut text = crate::monitor::prometheus_body(sdk, &observed, &totals, &gauges);
    text.push_str(&moqui_core::telemetry::client::metrics_text(&state.factory, true));
    Response::builder()
        .status(200)
        .header("content-type", "text/plain; version=0.0.4; charset=utf-8")
        .body(axum::body::Body::from(text))
        .unwrap_or_else(|_| Response::new(axum::body::Body::empty()))
}

async fn dispatch_screen(
    State(state): State<Arc<HttpState>>,
    ConnectInfo(peer): ConnectInfo<SocketAddr>,
    request: Request,
) -> Response {
    let over_tls = request.extensions().get::<TlsConnection>().is_some();
    let client = request
        .extensions()
        .get::<ClientAddr>()
        .map_or(peer.ip(), |client| client.0);
    let (parts, body) = request.into_parts();
    let trace_context = parts.extensions.get::<moqui_core::telemetry::TraceContext>().cloned();
    let mut web = WebRequest::new(parts.method.as_str(), parts.uri.path());
    web.https = over_tls || forwarded_https(&parts.headers, peer.ip(), state.guard.conf().addressing());
    web.peer_ip = peer.ip().to_string();
    web.via = parts
        .extensions
        .get::<moqui_core::web::RequestVia>()
        .copied()
        .unwrap_or_default();
    // which listener it came over, for the listener services' lockout guard (plans/archive/Runtime-Config.md §3.6)
    web.listener = parts.extensions.get::<OnListener>().map(|on| on.name.to_string());
    web.headers = header_map(&parts.headers, state.guard.conf().addressing().header());
    web.query = moqui_core::web::form_pairs(parts.uri.query().unwrap_or(""));
    web.raw_query = parts.uri.query().map(str::to_string);
    // The limit is `webapp-list/webapp[webroot]/web-protection/requests@max-body` (10 MiB), or `webapp-list/webapp[webroot]/web-protection/requests@max-upload` for a multipart body, and it stops the read.
    let mut limit = moqui_core::web::body_limit_for(Some(&state.factory), &web);
    let declared = parts
        .headers
        .get(axum::http::header::CONTENT_LENGTH)
        .and_then(|value| value.to_str().ok())
        .and_then(|value| value.parse::<usize>().ok());
    // a body that may be larger than an anonymous request may send (an upload, a servlet's larger max-body) needs a
    // user (SEC-RTE-07, SEC-RTE-84)
    let mut has_user = None;
    if let Some(anonymous) = moqui_core::web::anonymous_upload_limit(Some(&state.factory), &web) {
        if declared.is_none_or(|length| length > anonymous) {
            let user = upload_has_user(&state, &parts.headers, web.https, client).await;
            has_user = Some(user);
            if !user {
                limit = anonymous;
            }
        }
    }
    if declared.is_some_and(|length| length > limit) {
        return plain(413, &format!("request body is larger than {limit} bytes"));
    }
    let upload = moqui_core::web::is_multipart(&web);
    if upload {
        let content_type = web.header("content-type").unwrap_or("").to_string();
        // an upload's place among those arriving; past the share of uploads with no user, only one that names a user
        // (SEC-RTE-91)
        let has_user = match has_user {
            Some(user) => user,
            None if state.uploads.anonymous_room(&state.limits) => false,
            None => upload_has_user(&state, &parts.headers, web.https, client).await,
        };
        let per_client = upload::per_client_key(&state, peer.ip(), client, has_user);
        let slot = match state.uploads.take(&state.limits, per_client, has_user) {
            Ok(slot) => slot,
            Err(refused) => return refused.response(),
        };
        let read = read_multipart(&state, body, limit, &content_type, &web.path, client, slot);
        match read.await {
            Ok(parsed) => web.multipart = Some(Arc::new(parsed)),
            Err(refused) => return refused.response(),
        }
    } else {
        let bytes = match read_body(&state, body, limit).await {
            Ok(bytes) => bytes,
            Err(refused) => return refused.response(),
        };
        web.body = bytes.to_vec();
    }
    // the shared admission (queue age, abandonment, overload; HL-006): a request whose client has gone (the deadline
    // passed, the client went away) before a worker took it is not run
    let serve_factory = Arc::clone(&state.factory);
    let guard = Arc::clone(&state.guard);
    // web protection again for the screen path the request reaches, once the worker has resolved it (SEC-WEB-81)
    let reached_check = {
        let guard = Arc::clone(&state.guard);
        let raw_host = parts
            .headers
            .get(axum::http::header::HOST)
            .and_then(|value| value.to_str().ok())
            .or_else(|| parts.uri.authority().map(axum::http::uri::Authority::as_str))
            .unwrap_or_default();
        let host = crate::guard::request_host(raw_host);
        let (method, path, headers) = (
            parts.method.to_string(),
            parts.uri.path().to_string(),
            parts.headers.clone(),
        );
        Box::new(move |reached: &[String]| {
            let refused = guard
                .check_reached(client, &host, &method, &path, reached, &headers)
                .err()?;
            let response = refused.response;
            let retry_after = response
                .headers()
                .get(axum::http::header::RETRY_AFTER)
                .and_then(|value| value.to_str().ok())
                .and_then(|value| value.parse().ok());
            Some(moqui_core::web::reached::PathRefusal {
                status: response.status().as_u16(),
                retry_after,
            })
        }) as moqui_core::web::reached::ReachedCheck
    };
    let worker_trace = trace_context.clone();
    // a page past the screen facade's stream-threshold goes as it renders: its head comes first, then its body
    // (docs/ui/Screen-Output.md); a smaller one comes whole as the job's answer
    let (head_tx, mut head_rx) = tokio::sync::oneshot::channel::<WebResponse>();
    let (body_tx, body_rx) = tokio::sync::mpsc::channel(stream::QUEUED);
    // a HEAD's body is never read, so it is not written as it comes: the render would wait on it for the write timeout
    let head_only = web.method.eq_ignore_ascii_case("HEAD");
    let stall = state.limits.write.unwrap_or(DEFAULT_STREAM_STALL);
    let sink = (!head_only).then(|| stream::ScreenSink::new(head_tx, body_tx, stall));
    let served = admission::run(
        Arc::clone(&state.factory),
        Arc::clone(&state.guard),
        state.guard.conf().queue_timeout,
        move || {
            let _trace = moqui_core::telemetry::attach(worker_trace);
            let sink = sink.map(|sink| Box::new(sink) as Box<dyn moqui_core::web::stream::OutputSink>);
            let response = moqui_core::web::reached::with_reached_check(reached_check, || {
                moqui_core::screen::serve_to(&serve_factory, web, sink)
            });
            if moqui_core::web::take_auth_failure() {
                guard.record(client, Event::AuthFailure);
            }
            response
        },
    );
    // an upload was exempt from the request deadline while it arrived; its screen has the deadline, up to its head
    let deadline = state.limits.request.filter(|_| upload);
    let served = async move {
        match deadline {
            Some(deadline) => tokio::time::timeout(deadline, served).await.ok(),
            None => Some(served.await),
        }
    };
    tokio::pin!(served);
    let served = tokio::select! {
        biased;
        head = &mut head_rx => match head {
            Ok(head) => {
                // the job goes on writing the body; its answer is only what the request ended with, not sent
                let _trace = moqui_core::telemetry::attach(trace_context);
                let body = axum::body::Body::new(crate::channel_body::ChannelBody::new(body_rx));
                return respond(head, body);
            }
            // the response stayed whole: the job's answer is it
            Err(_) => served.await,
        },
        served = &mut served => served,
    };
    match served {
        None => plain(504, "the request took too long"),
        Some(Ok(response)) => {
            // Only the synchronous body construction uses this guard; the stream
            // captures an owned handle for its transfer workers before it returns.
            let _trace = moqui_core::telemetry::attach(trace_context);
            from_web(&state.factory, response)
        }
        Some(Err(refusal)) => refusal.response(&state.guard),
    }
}

/// How long a screen response being written waits for a client that takes nothing, when the conf has no
/// `write-timeout`.
const DEFAULT_STREAM_STALL: Duration = Duration::from_secs(60);

/// Why [`read_body`] or [`read_multipart`] stopped.
pub(crate) enum BodyRefused {
    /// More than this many bytes.
    TooLarge(usize),
    TimedOut,
    /// An upload that does not follow its boundary.
    Malformed(String),
    /// An upload that could not be spooled.
    Failed(String),
    /// The uploads being read fill the spool (`webapp-list/webapp[webroot]/web-protection/requests@max-spool`), or are
    /// as many as `max-uploads`.
    SpoolFull,
}

impl BodyRefused {
    pub(crate) fn response(&self) -> Response {
        match self {
            Self::TooLarge(limit) => plain(413, &format!("request body is larger than {limit} bytes")),
            Self::TimedOut => plain(408, "the request body did not arrive in time"),
            Self::Malformed(why) => plain(400, why),
            Self::Failed(why) => internal_error(why),
            Self::SpoolFull => plain(503, "the server is taking too many uploads; try again later"),
        }
    }
}

/// The request body, up to `limit` bytes and within `webapp-list/webapp[webroot]/web-protection/requests@body-timeout`.
pub(crate) async fn read_body(
    state: &HttpState,
    body: axum::body::Body,
    limit: usize,
) -> Result<bytes::Bytes, BodyRefused> {
    let read = axum::body::to_bytes(body, limit.saturating_add(1));
    let read = match state.limits.body {
        Some(timeout) => tokio::time::timeout(timeout, read)
            .await
            .map_err(|_| BodyRefused::TimedOut)?,
        None => read.await,
    };
    match read {
        Ok(bytes) if bytes.len() <= limit => Ok(bytes),
        _ => Err(BodyRefused::TooLarge(limit)),
    }
}

/// A 500 that names an error id instead of `detail`, which may hold SQL, paths or entity names. The detail goes
/// to the error log under the same id.
pub(crate) fn internal_error(detail: &str) -> Response {
    static NEXT: AtomicU64 = AtomicU64::new(0);
    let id = format!(
        "{:x}-{:x}",
        crate::logging::now_millis(),
        NEXT.fetch_add(1, Ordering::Relaxed)
    );
    tracing::error!("request failed, error id {id}: {detail}");
    plain(500, &format!("internal error, id {id}"))
}

/// A route of the host (a socket, `/dav`, `/health`...) on a host whose `webroot` root screen says
/// `framework-routes="refuse"` is Not Found, but for git over HTTP and Git LFS under `/git/` (git at a public site's
/// page URL among them, served at its `/git/` path, [`crate::git_http::page_request`]) and the CI runner REST under
/// `/ci/runner/` ([`moqui_core::web::reserved::served_on_refusing_host`]): each has its own authentication and the web
/// protection's checks, and a site's host is where its clones and runners are pointed.
async fn refuse_on_site_host(
    State(factory): State<Arc<ExecutionContextFactory>>,
    request: Request,
    next: Next,
) -> Response {
    let host = request
        .headers()
        .get(axum::http::header::HOST)
        .and_then(|value| value.to_str().ok())
        .or_else(|| request.uri().host())
        .unwrap_or("");
    if !moqui_core::web::reserved::served_on_refusing_host(request.uri().path())
        && moqui_core::screen::info::host_refuses_framework_routes(&factory, host)
    {
        let mut response = Response::new(axum::body::Body::from("Not found"));
        *response.status_mut() = axum::http::StatusCode::NOT_FOUND;
        response.headers_mut().insert(
            axum::http::header::CONTENT_TYPE,
            axum::http::HeaderValue::from_static("text/plain; charset=utf-8"),
        );
        return response;
    }
    next.run(request).await
}

/// A request `serve_request` marked for an edge node's terminate forward goes down its node's link instead of to the
/// route.
async fn edge_forward(mut request: Request, next: Next) -> Response {
    match request.extensions_mut().remove::<Forward>() {
        Some(forward) => forward.send(request).await,
        None => next.run(request).await,
    }
}

/// Gives each answer made here the conf's security headers it does not set itself, over the router's routes and the
/// refusals before it (`moqui_core::web::missing_security_headers`): `nosniff`, a policy of who may frame it, and HSTS over
/// https. A WebSocket's 101 is left as it is.
fn security_headers(factory: &Arc<ExecutionContextFactory>) -> serve::SecurityHeaders {
    let factory = Arc::clone(factory);
    Arc::new(move |https: bool, host: &str, path: &str, response: &mut Response| {
        if response.status() == axum::http::StatusCode::SWITCHING_PROTOCOLS {
            return;
        }
        let present = response
            .headers()
            .iter()
            .map(|(name, value)| {
                let value = String::from_utf8_lossy(value.as_bytes()).into_owned();
                (name.as_str().to_string(), value)
            })
            .collect();
        let status = response.status().as_u16();
        let (added, policy) = moqui_core::web::missing_security_headers(&factory, https, host, path, status, present);
        let headers = response.headers_mut();
        for (name, value) in added {
            if let (Ok(name), Ok(value)) = (
                axum::http::HeaderName::try_from(name),
                axum::http::HeaderValue::try_from(value),
            ) {
                headers.append(name, value);
            }
        }
        if let Some(policy) = policy.and_then(|policy| axum::http::HeaderValue::try_from(policy).ok()) {
            headers.insert(axum::http::header::CONTENT_SECURITY_POLICY, policy);
        }
    })
}

/// Whether the request log is on: the `logging` `request-log`, read once.
fn request_log_on() -> bool {
    static ON: std::sync::OnceLock<bool> = std::sync::OnceLock::new();
    *ON.get_or_init(|| moqui_core::context::conf_env::setting("logging@request-log") == "true")
}

/// One SERVER root span for every route but the OTLP receiver and probes, including refusals before the screen worker.
async fn log_http(State(state): State<RequestTelemetry>, mut request: Request, next: Next) -> Response {
    // Instrumenting collector traffic would produce more telemetry for the collector to send back, and probes and
    // deploy markers would fill the request history with polling.
    // Browser RUM posts (/rum/traces, /rum/logs, /rum/replay) are the same: telemetry about telemetry.
    if matches!(
        request.uri().path(),
        "/v1/traces" | "/v1/logs" | "/v1/metrics" | "/v1/annotations" | "/v1/recovery" | "/health" | "/metrics"
    ) || request.uri().path().starts_with("/rum/")
    {
        return next.run(request).await;
    }
    use moqui_core::telemetry::{SpanKind, TraceContext};
    use moqui_lib::object::Value;
    let parent = TraceContext::extract(
        &request_header(request.headers(), "traceparent"),
        &request_header(request.headers(), "tracestate"),
    );
    let telemetry = &state.telemetry;
    let mut span = telemetry.start_span(request.method().as_str(), SpanKind::Server, parent);
    if let Some(context) = span.context() {
        request.extensions_mut().insert(context);
    }
    let started = std::time::Instant::now();
    let method = request.method().as_str().to_string();
    let https = request.extensions().get::<HttpsRequest>().is_some();
    let client_ip = request
        .extensions()
        .get::<ClientAddr>()
        .map(|client| client.0.to_string())
        .or_else(|| {
            request
                .extensions()
                .get::<ConnectInfo<SocketAddr>>()
                .map(|peer| peer.0.ip().to_string())
        })
        .unwrap_or_default();
    let host = request_header(request.headers(), "host");
    // a token route's token is its credential: the log has `/i/:token/...` for the path, a Referer and a returnTo
    let token_routes = (state.token_routes)();
    let path = moqui_core::screen::token_route::redact_url(&token_routes, request.uri().path()).into_owned();
    let query = request.uri().query().unwrap_or("").to_string();
    let version = request.version();
    let referrer = request_header(request.headers(), "referer");
    let agent = request_header(request.headers(), "user-agent");
    let kept = |text: &str| crate::logging::kept_in_trace(text, (state.hide_addresses)());
    let kept_url = |text: &str| crate::logging::kept_url_in_trace(text, (state.hide_addresses)());
    span.set_attribute("http.request.method", Value::string(&method));
    span.set_attribute("url.path", Value::string(kept_url(&path)));
    span.set_attribute("url.scheme", Value::string(if https { "https" } else { "http" }));
    span.set_attribute("server.address", Value::string(&host));
    span.set_attribute("client.address", Value::string(kept(&client_ip)));
    // not by the shape of an address: 120.0.0.0 is a version of a browser
    span.set_attribute(
        "user_agent.original",
        Value::string(crate::logging::kept_in_trace(&agent, false)),
    );
    let all_values = (state.all_query_values)();
    span.set_attribute(
        "url.query",
        Value::string(kept_url(&redacted_query(&query, &token_routes, all_values))),
    );
    span.set_attribute(
        "http.request.header.referer",
        Value::string(kept_url(&redacted_referer(&referrer, &token_routes, all_values))),
    );
    span.set_attribute("network.protocol.version", Value::string(format!("{version:?}")));
    // A browser page's later requests name the page's trace; it is recorded, never used as a parent.
    let page_trace = request_header(request.headers(), "x-moqui-page-trace");
    if page_trace.len() == 32
        && page_trace
            .bytes()
            .all(|byte| byte.is_ascii_digit() || (b'a'..=b'f').contains(&byte))
        && page_trace.bytes().any(|byte| byte != b'0')
    {
        span.set_attribute("moqui.page.trace_id", Value::string(page_trace));
    }
    if let Some(shed_note) = request.extensions().get::<crate::guard::ShedNote>().copied() {
        span.set_attribute("moqui.shed.limited", Value::Bool(true));
        span.set_attribute("moqui.shed.enforced", Value::Bool(false));
        span.set_attribute("moqui.cpu.ewma", Value::F64(shed_note.cpu_ewma));
        span.set_attribute("moqui.request.queue_wait_ms_ewma", Value::F64(shed_note.queue_wait_ms));
    }
    let response = next.run(request).await;
    if let Some(length) = response
        .headers()
        .get("content-length")
        .and_then(|v| v.to_str().ok())
        .and_then(|v| v.parse::<i64>().ok())
    {
        span.set_attribute("http.response.body.size", Value::I64(length));
    }
    span.set_attribute(
        "http.response.header.content-type",
        Value::string(request_header(response.headers(), "content-type")),
    );

    let identity = response.extensions().get::<LoggedIdentity>().cloned();
    let route = identity
        .as_ref()
        .and_then(|identity| identity.attributes.get("moqui.artifact.name"))
        .and_then(Value::as_str)
        .unwrap_or("unmatched");
    span.set_attribute("http.route", Value::string(route));
    span.set_attribute(
        "moqui.http.time_to_first_byte",
        Value::F64(started.elapsed().as_secs_f64() * 1000.0),
    );
    span.set_attribute(
        "http.response.status_code",
        Value::I64(i64::from(response.status().as_u16())),
    );
    let mut has_error = false;
    if let Some(identity) = &identity {
        for (key, value) in &identity.attributes {
            if key != "exception.message" {
                span.set_attribute(key, value.clone());
            }
        }
        if let Some(error) = identity.attributes.get("exception.message").and_then(Value::as_str) {
            // a refusal's message may name the client's address
            let error = kept(error);
            span.set_attribute("exception.message", Value::string(&error));
            span.set_error(&error);
            has_error = true;
        }
        if let Some(session) = &identity.session {
            span.set_attribute("session.id", Value::string(session_tag(session)));
        }
        if let Some(user) = &identity.user_id {
            span.set_attribute("user.id", Value::string(user));
        }
        if let Some(visitor) = &identity.visitor_id {
            span.set_attribute("moqui.visitor.id", Value::string(visitor));
        }
        if let Some(visit) = &identity.visit_id {
            span.set_attribute("moqui.visit.id", Value::string(visit));
        }
    }
    // The request log (logging@request-log="true"): one line per request with its user and status, so a client's
    // failing calls (a send that stays queued) can be traced. The path is redacted as the span's is; no query, no header.
    if request_log_on() {
        let user = identity
            .as_ref()
            .and_then(|identity| identity.user_id.as_deref())
            .unwrap_or("-");
        tracing::info!(
            target: "moqui_host::request_log",
            "{method} {path} {status} {ms} ms user={user} client={client_ip} route={route}",
            status = response.status().as_u16(),
            ms = started.elapsed().as_millis(),
        );
    }
    // A server error keeps the request's own error, which names its error group.
    if response.status().is_server_error() && !has_error {
        span.set_error("HTTP server error");
    }
    // A response head is ready before a streamed body has been consumed. Keep the
    // owned root on the body, without holding a request worker or thread context.
    if !span.is_recording() {
        return response;
    }
    let completion = RequestCompletion {
        span: Some(span),
        telemetry: Arc::clone(telemetry),
        started,
        method,
        route: route.to_owned(),
        status: response.status().as_u16(),
        bytes: 0,
    };
    let bodyless = completion.method == "HEAD"
        || response.status().is_informational()
        || matches!(response.status().as_u16(), 204 | 304);
    response.map(|body| {
        let mut body = TelemetryBody {
            inner: body,
            completion,
        };
        if bodyless || hyper::body::Body::is_end_stream(&body.inner) {
            body.completion.finish(None);
        }
        axum::body::Body::new(body)
    })
}

struct RequestCompletion {
    span: Option<moqui_core::telemetry::Span>,
    telemetry: Arc<moqui_core::telemetry::Telemetry>,
    started: std::time::Instant,
    method: String,
    route: String,
    status: u16,
    bytes: u64,
}

impl RequestCompletion {
    fn finish(&mut self, error: Option<&str>) {
        use moqui_lib::object::Value;
        let Some(mut span) = self.span.take() else {
            return;
        };
        span.set_attribute(
            "http.response.body.size",
            Value::I64(self.bytes.min(i64::MAX as u64) as i64),
        );
        span.set_attribute("moqui.http.response.completed", Value::Bool(error.is_none()));
        if let Some(error) = error {
            span.set_error(error);
        }
        self.telemetry.record_duration(
            "http.server.request.duration",
            self.started.elapsed().as_secs_f64(),
            [
                ("http.request.method".into(), Value::string(&self.method)),
                ("http.route".into(), Value::string(&self.route)),
                ("http.response.status_code".into(), Value::I64(i64::from(self.status))),
            ]
            .into_iter()
            .collect(),
        );
        span.finish();
    }
}

struct TelemetryBody {
    inner: axum::body::Body,
    completion: RequestCompletion,
}

impl hyper::body::Body for TelemetryBody {
    type Data = bytes::Bytes;
    type Error = axum::Error;

    fn poll_frame(
        self: std::pin::Pin<&mut Self>,
        context: &mut std::task::Context<'_>,
    ) -> std::task::Poll<Option<Result<hyper::body::Frame<Self::Data>, Self::Error>>> {
        use std::task::Poll;
        let this = self.get_mut();
        let next = std::pin::Pin::new(&mut this.inner).poll_frame(context);
        match &next {
            Poll::Ready(Some(Ok(frame))) => {
                if let Some(data) = frame.data_ref() {
                    this.completion.bytes = this.completion.bytes.saturating_add(data.len() as u64);
                }
                if this.inner.is_end_stream() {
                    this.completion.finish(None);
                }
            }
            Poll::Ready(None) => this.completion.finish(None),
            Poll::Ready(Some(Err(error))) => this.completion.finish(Some(&error.to_string())),
            Poll::Pending => {}
        }
        next
    }

    fn is_end_stream(&self) -> bool {
        self.inner.is_end_stream()
    }

    fn size_hint(&self) -> hyper::body::SizeHint {
        self.inner.size_hint()
    }
}

impl Drop for TelemetryBody {
    fn drop(&mut self) {
        if hyper::body::Body::is_end_stream(&self.inner) {
            self.completion.finish(None);
        } else {
            self.completion.finish(Some("response body dropped before completion"));
        }
    }
}

/// The query parameters whose values a request span keeps by default: paging, order and render mode, which carry no
/// person's data and say what the request did.
const KEPT_QUERY_VALUES: [&str; 6] = [
    "pageIndex",
    "pageSize",
    "orderByField",
    "renderMode",
    "lastStandalone",
    "_uiType",
];

/// The `url.query` of a request span (SEC-TLS-18): every parameter's name, and the value only of [`KEPT_QUERY_VALUES`],
/// the rest `[…]`, since a value is often a search term (a name, an address, a phone number) or a record id, and spans
/// go to every `SYSTEM_APP` reader and to an outside collector. With `<telemetry query-values="all">` every value is
/// kept, for debugging, but a secret's (the framework's one secret-name rule: `api_key` is, `primaryKeyId` is not) is
/// `[REDACTED]` and a path or URL under a token route (a sign-in step's `returnTo`) loses its token.
fn redacted_query(query: &str, token_routes: &moqui_core::screen::token_route::Redaction, all_values: bool) -> String {
    moqui_core::web::form_pairs(query)
        .into_iter()
        .map(|(name, value)| {
            let value = if moqui_core::telemetry::sensitive_key(&name) {
                "[REDACTED]".into()
            } else if all_values || KEPT_QUERY_VALUES.contains(&name.as_str()) {
                moqui_core::screen::token_route::redact_url(token_routes, &value).into_owned()
            } else {
                "[…]".into()
            };
            format!("{name}={value}")
        })
        .collect::<Vec<_>>()
        .join("&")
}

/// The Referer of a request span: its token route's token and any secret it writes out taken out, and its query as
/// [`redacted_query`] keeps one, with no fragment (SEC-TLS-18).
fn redacted_referer(
    referrer: &str,
    token_routes: &moqui_core::screen::token_route::Redaction,
    all_values: bool,
) -> String {
    let cleaned =
        moqui_core::screen::token_route::redact_url(token_routes, &moqui_core::telemetry::redact_text(referrer))
            .into_owned();
    if all_values {
        return cleaned;
    }
    let without_fragment = cleaned.split_once('#').map_or(cleaned.as_str(), |(before, _)| before);
    match without_fragment.split_once('?') {
        Some((base, query)) => format!("{base}?{}", redacted_query(query, token_routes, false)),
        None => without_fragment.to_string(),
    }
}

fn request_header(headers: &axum::http::HeaderMap, name: &str) -> String {
    headers
        .get(name)
        .and_then(|value| value.to_str().ok())
        .unwrap_or("")
        .to_string()
}

/// `X-Forwarded-Proto` is believed only when `client-ip-header` marks a reverse proxy in front, and `peer` is one of
/// the `trusted-proxies` when there are any. A direct client could otherwise force `Secure` cookies and HSTS.
pub(crate) fn forwarded_https(
    headers: &axum::http::HeaderMap,
    peer: IpAddr,
    addressing: &moqui_core::web::address::ClientAddressing,
) -> bool {
    forwarded(headers, peer, addressing, "x-forwarded-proto").is_some_and(|proto| proto.eq_ignore_ascii_case("https"))
}

/// A believed proxy's forwarding header `name` (`x-forwarded-proto`, `-host`, `-port`) of a request from `peer`, read
/// from the hop the client address is read from, never a value the client sent ahead of a proxy that appends
/// (`ClientAddressing::forwarded_value`, SEC-WEB-91); `None` when the peer is not believed.
pub(crate) fn forwarded(
    headers: &axum::http::HeaderMap,
    peer: IpAddr,
    addressing: &moqui_core::web::address::ClientAddressing,
    name: &str,
) -> Option<String> {
    addressing.forwarded_value(
        peer,
        client_header(headers, addressing).as_deref(),
        forwarding_header(headers, name).as_deref(),
    )
}

/// A forwarding header, all its lines as one list (`web::address::header_list`); `None` only when there is none.
pub(crate) fn forwarding_header(headers: &axum::http::HeaderMap, name: &str) -> Option<String> {
    moqui_core::web::address::header_list(headers.get_all(name).iter().map(|value| value.as_bytes()))
}

/// The conf's `client-ip-header` of a request, as [`forwarding_header`]; `None` with none configured.
pub(crate) fn client_header(
    headers: &axum::http::HeaderMap,
    addressing: &moqui_core::web::address::ClientAddressing,
) -> Option<String> {
    let name = addressing.header();
    (!name.is_empty()).then(|| forwarding_header(headers, name)).flatten()
}

/// Whether credentials may be taken over a request's transport: the listener's TLS, a believed proxy's
/// `X-Forwarded-Proto: https`, or a client on this machine. Behind a believed proxy the client is the address the
/// proxy names in `client-ip-header`, never the socket peer: every request a proxy on this host passes has a loopback
/// peer, and one it passes without naming its client is not taken as local (SEC-AI-11, SEC-GIT-09).
pub(crate) fn secure_transport(
    over_tls: bool,
    headers: &axum::http::HeaderMap,
    peer: IpAddr,
    addressing: &moqui_core::web::address::ClientAddressing,
) -> bool {
    if over_tls || forwarded_https(headers, peer, addressing) {
        return true;
    }
    let peer = peer.to_canonical();
    if addressing.believes(peer) {
        let named = client_header(headers, addressing).filter(|value| !value.trim().is_empty());
        return named.is_some_and(|named| addressing.resolve(peer, Some(&named)).is_loopback());
    }
    peer.is_loopback()
}

/// [`secure_transport`] for a request: a client an edge node names is never on this machine, whatever address it
/// arrives from (SEC-CLU-01), so over the edge only TLS or a believed proxy's https counts.
pub(crate) fn secure_request(
    over_tls: bool,
    parts: &axum::http::request::Parts,
    peer: IpAddr,
    addressing: &moqui_core::web::address::ClientAddressing,
) -> bool {
    let via = parts
        .extensions
        .get::<moqui_core::web::RequestVia>()
        .copied()
        .unwrap_or_default();
    if via == moqui_core::web::RequestVia::Edge {
        return over_tls || forwarded_https(&parts.headers, peer, addressing);
    }
    secure_transport(over_tls, &parts.headers, peer, addressing)
}

/// The headers of a request by lowercase name, repeated ones joined; one that is not ASCII is left out, but a forwarding
/// header (`client_ip_header`, the conf's, is one) is always there when it was sent ([`forwarding_header`]).
pub(crate) fn header_map(headers: &axum::http::HeaderMap, client_ip_header: &str) -> BTreeMap<String, String> {
    let mut map = BTreeMap::new();
    for name in headers.keys() {
        if moqui_core::web::address::is_forwarding(name.as_str(), client_ip_header) {
            map.extend(forwarding_header(headers, name.as_str()).map(|value| (name.as_str().to_string(), value)));
            continue;
        }
        let values: Vec<&str> = headers
            .get_all(name)
            .iter()
            .filter_map(|value| value.to_str().ok())
            .collect();
        if values.is_empty() {
            continue;
        }
        // Repeated headers are one list, as the servlet's `getHeader` joins them; cookies are pairs split on `;`
        // (RFC 6265), so a second `Cookie` header must not run into the last pair of the first.
        let separator = if *name == axum::http::header::COOKIE {
            "; "
        } else {
            ", "
        };
        map.insert(name.as_str().to_ascii_lowercase(), values.join(separator));
    }
    map
}

fn readiness(factory: &ExecutionContextFactory) -> bool {
    pool_stats(factory).is_some()
}

fn pool_stats(factory: &ExecutionContextFactory) -> Option<PoolStats> {
    let facade = factory.entity()?;
    let transactions = facade.transactions_for("moqui.basic.Enumeration").ok()?;
    Some(transactions.stats())
}

/// Whether `/health` and `/metrics` answer a request ([`moqui_core::web::status`], the rule of `/status` too).
fn status_allowed(
    state: &HttpState,
    peer: IpAddr,
    client: Option<axum::Extension<ClientAddr>>,
    via: Option<axum::Extension<moqui_core::web::RequestVia>>,
    headers: &axum::http::HeaderMap,
) -> bool {
    use moqui_core::web::status;
    let names = headers.keys().map(axum::http::HeaderName::as_str);
    status::allowed(
        &state.factory.webapp_setting("webroot", "status-ips"),
        peer,
        client.map_or(peer, |client| client.0 .0),
        via.map(|via| via.0).unwrap_or_default(),
        status::forwarded_unnamed(names, peer, state.guard.conf().addressing()),
    )
}

fn from_web(factory: &Arc<moqui_core::context::ExecutionContextFactory>, mut response: WebResponse) -> Response {
    let body = match response.stream.take() {
        Some(stream) => crate::source_body::body(Arc::clone(factory), stream),
        None => axum::body::Body::from(std::mem::take(&mut response.body)),
    };
    respond(response, body)
}

/// The response of `response`'s status, headers and log identity, with `body`.
fn respond(response: WebResponse, body: axum::body::Body) -> Response {
    let http_log = response.http_log;
    let mut builder = Response::builder().status(response.status);
    for (name, value) in response.headers {
        builder = builder.header(name, value);
    }
    let mut built = builder
        .body(body)
        .unwrap_or_else(|_| plain(500, "could not build the response"));
    if !http_log.attributes.is_empty() || http_log.session.is_some() || http_log.visitor_id.is_some() {
        built.extensions_mut().insert(LoggedIdentity {
            attributes: http_log.attributes,
            user_id: http_log.user_id,
            visit_id: http_log.visit_id,
            session: http_log.session,
            visitor_id: http_log.visitor_id,
        });
    }
    built
}

/// The responses worth compressing: text (and JSON, JavaScript, XML, SVG, WebAssembly) over 32 bytes, not a range
/// (whose `Content-Range` names the bytes as they are). Media, archives, PDFs and git packs are compressed already, and
/// compressing one would also lose its `Content-Length` and ranges.
#[derive(Clone, Copy)]
struct Compressible;

impl tower_http::compression::Predicate for Compressible {
    fn should_compress<B>(&self, response: &axum::http::Response<B>) -> bool
    where
        B: axum::body::HttpBody,
    {
        if response.status() == axum::http::StatusCode::PARTIAL_CONTENT
            || response.headers().contains_key(axum::http::header::CONTENT_RANGE)
        {
            return false;
        }
        let small = response
            .headers()
            .get(axum::http::header::CONTENT_LENGTH)
            .and_then(|value| value.to_str().ok())
            .and_then(|value| value.parse::<u64>().ok())
            .is_some_and(|length| length <= 32);
        let kind = response
            .headers()
            .get(axum::http::header::CONTENT_TYPE)
            .and_then(|value| value.to_str().ok())
            .map(|value| value.split(';').next().unwrap_or("").trim().to_ascii_lowercase())
            .unwrap_or_default();
        // The compressor flushes what it has whenever the body waits for more, so a body written as it is made (a
        // screen sent as it renders) still reaches the client as it comes. An event stream is left as it is: each of
        // its small frames would be flushed alone, for little gain, and some proxies hold a compressed one back.
        !small
            && kind != "text/event-stream"
            && (kind.starts_with("text/")
                || kind.ends_with("+json")
                || kind.ends_with("+xml")
                || matches!(
                    kind.as_str(),
                    "application/json"
                        | "application/javascript"
                        | "application/xml"
                        | "application/wasm"
                        | "application/x-www-form-urlencoded"
                        | "application/graphql"
                        | "image/svg+xml"
                        | "image/x-icon"
                        | "font/ttf"
                        | "font/otf"
                        | "application/vnd.ms-fontobject"
                ))
    }
}

fn json(status: u16, body: &str) -> Response {
    Response::builder()
        .status(status)
        .header("content-type", "application/json")
        .body(axum::body::Body::from(body.to_string()))
        .unwrap_or_else(|_| plain(500, "could not build the response"))
}

pub(crate) fn plain(status: u16, body: &str) -> Response {
    Response::builder()
        .status(status)
        .header("content-type", "text/plain; charset=utf-8")
        .body(axum::body::Body::from(body.to_string()))
        .unwrap_or_else(|_| Response::new(axum::body::Body::empty()))
}

#[cfg(all(test, unix))]
mod signal_tests {
    use std::io::BufRead;
    use std::process::{Command, Stdio};
    use std::time::Duration;

    /// A restart asked for from the app ends the listeners as a signal does (plans/archive/design-dev-aide.md 6.5); `serve` then
    /// runs the binary again.
    #[test]
    fn a_restart_request_shuts_down_as_a_signal_does() {
        tokio::runtime::Runtime::new().unwrap().block_on(async {
            let (_stop, receiver) = tokio::sync::oneshot::channel();
            let (notify, notified) = tokio::sync::watch::channel(false);
            moqui_core::devtools::restart::set_shutdown(|| super::RESTART.notify_one());
            let shutdown = tokio::spawn(super::shutdown(receiver, notify, super::Termination::listen()));
            assert!(moqui_core::devtools::restart::request_restart());
            tokio::time::timeout(Duration::from_secs(5), shutdown)
                .await
                .expect("shutdown did not end")
                .unwrap();
            assert!(*notified.borrow());
            assert!(moqui_core::devtools::restart::restart_requested());
        });
    }

    /// A stdin read to its end on a thread is ready only once the writer closes it.
    #[test]
    fn the_stdin_watch_ends_when_its_input_closes() {
        struct Pipe(std::sync::mpsc::Receiver<u8>);
        impl std::io::Read for Pipe {
            fn read(&mut self, buf: &mut [u8]) -> std::io::Result<usize> {
                match self.0.recv() {
                    Ok(byte) if !buf.is_empty() => {
                        buf[0] = byte;
                        Ok(1)
                    }
                    _ => Ok(0),
                }
            }
        }
        tokio::runtime::Runtime::new().unwrap().block_on(async {
            let (writer, reader) = std::sync::mpsc::channel();
            let ended = super::read_to_end_on_thread(Pipe(reader));
            tokio::pin!(ended);
            writer.send(b'x').unwrap();
            assert!(tokio::time::timeout(Duration::from_millis(100), &mut ended)
                .await
                .is_err());
            drop(writer);
            tokio::time::timeout(Duration::from_secs(5), ended)
                .await
                .expect("the watch did not see the end")
                .unwrap();
        });
    }

    /// With `moqui_stop_on_stdin_close`, closing the process's stdin shuts it down as a signal does.
    #[test]
    fn closing_stdin_shuts_down_with_the_property() {
        const CHILD: &str = "MOQUI_SHUTDOWN_STDIN_TEST";
        if std::env::var_os(CHILD).is_some() {
            moqui_lib::env::set_property("moqui_stop_on_stdin_close", "true".to_string());
            tokio::runtime::Runtime::new().unwrap().block_on(async {
                let (_stop, receiver) = tokio::sync::oneshot::channel();
                let (notify, notified) = tokio::sync::watch::channel(false);
                tokio::time::timeout(
                    Duration::from_secs(10),
                    super::shutdown(receiver, notify, super::Termination::listen()),
                )
                .await
                .expect("closing stdin did not shut down");
                assert!(*notified.borrow());
            });
            return;
        }
        let mut child = Command::new(std::env::current_exe().unwrap())
            .args([
                "--exact",
                "http::signal_tests::closing_stdin_shuts_down_with_the_property",
                "--nocapture",
            ])
            .env(CHILD, "1")
            .stdin(Stdio::piped())
            .stdout(Stdio::null())
            .spawn()
            .unwrap();
        drop(child.stdin.take());
        let deadline = std::time::Instant::now() + Duration::from_secs(15);
        let status = loop {
            if let Some(status) = child.try_wait().unwrap() {
                break Some(status);
            }
            if std::time::Instant::now() > deadline {
                child.kill().unwrap();
                child.wait().unwrap();
                break None;
            }
            std::thread::sleep(Duration::from_millis(10));
        };
        assert!(status.is_some_and(|status| status.success()), "{status:?}");
    }

    #[test]
    fn process_signals_notify_graceful_shutdown() {
        const CHILD: &str = "MOQUI_SHUTDOWN_SIGNAL_TEST";
        if std::env::var_os(CHILD).is_some() {
            tokio::runtime::Runtime::new().unwrap().block_on(async {
                let (_stop, receiver) = tokio::sync::oneshot::channel();
                let (notify, mut notified) = tokio::sync::watch::channel(false);
                let shutdown = super::shutdown(receiver, notify, super::Termination::listen());
                tokio::pin!(shutdown);
                // Poll shutdown to register the signal handlers before telling the parent to send a signal.
                assert!(tokio::time::timeout(Duration::from_millis(50), &mut shutdown)
                    .await
                    .is_err());
                println!("signal handlers ready");
                shutdown.await;
                notified.changed().await.unwrap();
                assert!(*notified.borrow());
            });
            return;
        }
        for signal in ["-TERM", "-INT"] {
            let mut child = Command::new(std::env::current_exe().unwrap())
                .args([
                    "--exact",
                    "http::signal_tests::process_signals_notify_graceful_shutdown",
                    "--nocapture",
                    "--test-threads=1",
                ])
                .env(CHILD, "1")
                .stdout(Stdio::piped())
                .spawn()
                .unwrap();
            let stdout = child.stdout.take().unwrap();
            let (ready, receiver) = std::sync::mpsc::channel();
            let reader = std::thread::spawn(move || {
                for line in std::io::BufReader::new(stdout).lines().map_while(Result::ok) {
                    // The serial test harness writes its test-name prefix without a newline.
                    if line.ends_with("signal handlers ready") {
                        let _ = ready.send(());
                    }
                }
            });
            let registered = receiver.recv_timeout(Duration::from_secs(10)).is_ok();
            if registered {
                assert!(Command::new("kill")
                    .args([signal, &child.id().to_string()])
                    .status()
                    .unwrap()
                    .success());
            }
            let deadline = std::time::Instant::now() + Duration::from_secs(10);
            let status = loop {
                if let Some(status) = child.try_wait().unwrap() {
                    break Some(status);
                }
                if !registered || std::time::Instant::now() > deadline {
                    child.kill().unwrap();
                    child.wait().unwrap();
                    break None;
                }
                std::thread::sleep(Duration::from_millis(10));
            };
            reader.join().unwrap();
            assert!(
                registered && status.is_some_and(|status| status.success()),
                "{signal}: handlers ready={registered}, status={status:?}"
            );
        }
    }
}

/// The `session.id` of a request span: a digest of the session id, the first half of the session cookie, so a span's
/// reader (every `SYSTEM_APP` holder, and an outside collector with `otlp-endpoint`) can follow one session's requests
/// without holding what signs it in (SEC-TLS-18). 32 hex characters of its SHA-256, the same for each request of it.
pub(crate) fn session_tag(session_id: &str) -> String {
    use sha2::Digest as _;
    let digest = sha2::Sha256::digest(session_id.as_bytes());
    let mut tag = String::with_capacity(32);
    for byte in digest.iter().take(16) {
        tag.push_str(&format!("{byte:02x}"));
    }
    tag
}

#[cfg(test)]
#[path = "http_tests.rs"]
mod tests;
