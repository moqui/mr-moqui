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

//! Owned HTTP request and response. The host copies bytes in and writes bytes out.
//!
//! The slot is thread-local and cleared when its guard drops, including on panic.
//! A request-pool worker reuses its thread, so a leaked slot would leak into the next request.

use crate::context::conf_env;
use std::cell::RefCell;
use std::collections::{BTreeMap, BTreeSet, HashSet};

use base64::engine::general_purpose::STANDARD;
use base64::Engine;
use indexmap::IndexMap;
use moqui_lib::object::Value;

/// The port of the http:// URLs the server writes, 8080 when `http-port` is empty (the HTTP listener binds its own
/// `http-listen-port`, which no longer follows it: plans/archive/Runtime-Config.md §3.2).
///
/// # Errors
/// Returns an error for a non-numeric or out-of-range port.
pub fn effective_http_port(raw: &str) -> Result<u16, moqui_lib::error::Error> {
    let raw = raw.trim();
    if raw.is_empty() {
        return Ok(8080);
    }
    raw.parse()
        .map_err(|_| moqui_lib::error::Error::new(format!("the webroot webapp's http-port {raw} is not a port")))
}

/// Configured ports a local client can probe before opening another server on this runtime.
pub fn local_web_ports(runtime: &std::path::Path, framework: &std::path::Path) -> Vec<(&'static str, u16)> {
    let conf = crate::context::load_merged_conf(framework, runtime).ok();
    let setting = |attr: &str| {
        let selector = format!("{}@{attr}", crate::context::conf_env::WEBROOT);
        conf.as_ref()
            .map(|conf| crate::context::conf_env::conf_attribute(conf, &selector))
            .unwrap_or_else(|| crate::context::conf_env::webroot_setting(attr))
    };
    let mut ports = Vec::new();
    // each listener that is on, at its written port (plans/archive/Runtime-Config.md §3.2); 0 is a port of the kernel's choosing,
    // which no client can know beforehand
    for (scheme, listener) in [("https", "https-listen"), ("http", "http-listen")] {
        if !crate::context::conf_env::switch_on(&setting(&format!("{listener}-enabled"))) {
            continue;
        }
        let port: Option<u16> = setting(&format!("{listener}-port")).trim().parse().ok();
        if let Some(port) = port.filter(|port| *port != 0) {
            ports.push((scheme, port));
        }
    }
    ports
}

/// Configured HTTP port text for a URL. Invalid non-empty values are kept for listener validation.
pub fn http_url_port(raw: &str) -> String {
    effective_http_port(raw)
        .map(|port| port.to_string())
        .unwrap_or_else(|_| raw.to_string())
}

pub mod address;
pub mod endpoint;
pub mod error_info;
pub mod made;
#[cfg(test)]
mod misconfig;
pub mod multipart;
pub mod origin;
pub mod protection_view;
pub mod reached;
pub mod refusal_codes;
pub mod reserved;
pub mod servlet;
pub mod status;
pub mod stream;
pub(crate) mod upstream;
pub mod vault_policy;

use crate::context::{Error, ErrorKind, ExecutionContext};
use crate::entity::query_rest;
use crate::resource::source::TemporarySource;

/// The cap on a request body that is not multipart, unless `webapp-list/webapp[webroot]/web-protection/requests@max-body` says otherwise.
const DEFAULT_MAX_BODY: usize = 10 * 1024 * 1024;

thread_local! {
    static WEB: RefCell<Option<WebSlot>> = const { RefCell::new(None) };
    /// Set by a login with credentials that were not valid, for the host's web protection to count.
    static AUTH_FAILED: std::cell::Cell<bool> = const { std::cell::Cell::new(false) };
    /// Set when a token counted by itself rather than by the client's address (a CI job, runner or pool token) was
    /// looked up and found good, for the host's web protection to exempt that token's later requests.
    static TOKEN_VERIFIED: std::cell::Cell<bool> = const { std::cell::Cell::new(false) };
}

/// Mark the work on this thread as having found good the request's CI token (a job, runner or pool token), which is
/// counted by itself: the host's web protection then exempts that token from the per-address rate limits for a while
/// (`moqui-host`'s `guard`, docs/interfaces/Pipelines.md).
pub fn note_token_verified() {
    TOKEN_VERIFIED.with(|flag| flag.set(true));
}

/// Whether the work on this thread found the request's CI token good since the last call, and forget it.
pub fn take_token_verified() -> bool {
    TOKEN_VERIFIED.with(|flag| flag.replace(false))
}

/// Mark the work on this thread as having tried credentials that were not valid.
pub fn note_auth_failure() {
    AUTH_FAILED.with(|flag| flag.set(true));
}

/// Whether the work on this thread tried credentials that were not valid since the last call, and forget it. The
/// host asks after a request's job; a worker's cleanup forgets it so it does not reach the next job.
pub fn take_auth_failure() -> bool {
    AUTH_FAILED.with(|flag| flag.replace(false))
}

/// How a request reached this server, beside its peer's address (plans/archive/Terminal-Fancy.md §8.2): the host sets
/// it from the connection, and a client cannot.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum RequestVia {
    /// A connection to one of this server's listeners.
    #[default]
    Direct,
    /// The Desktop app's node in process: the app's own pages, with no network between.
    InProcess,
    /// The edge node's link: a client of the edge node, forwarded or tunneled (plans/archive/Edge-Node.md §5.3).
    Edge,
}

/// The headers a program's credential or a session's token comes in, lowercase. A request over plain HTTP that has one is
/// refused where https is on, not redirected: the program would go on sending it in the clear.
pub const CREDENTIAL_HEADERS: [&str; 7] = [
    "authorization",
    "api_key",
    "login_key",
    "moquisessiontoken",
    "sessiontoken",
    "x-csrf-token",
    "x-pass-client-secret",
];

/// One HTTP request, already read off the socket.
#[derive(Clone, Debug)]
pub struct WebRequest {
    pub method: String,
    pub path: String,
    pub https: bool,
    pub headers: BTreeMap<String, String>,
    /// Decoded query pairs in request order. A repeated name becomes a list parameter.
    pub query: Vec<(String, String)>,
    /// The query string as the client sent it, still encoded (the servlet's `getQueryString`), when the host has it.
    pub raw_query: Option<String>,
    pub body: Vec<u8>,
    /// A `multipart/form-data` body the host read as it arrived ([`multipart::MultipartReader`]), its large files
    /// spooled to disk; `body` is empty then.
    pub multipart: Option<std::sync::Arc<multipart::Parsed>>,
    pub peer_ip: String,
    pub session_cookie: Option<String>,
    pub visitor_cookie: Option<String>,
    /// How the request reached this server.
    pub via: RequestVia,
    /// The listener whose connection it came over (`HTTP`, `HTTPS`), as the host's connection says; none for one that
    /// came over none (in process, down the edge link). Which one the caller is on, for the listener services
    /// (plans/archive/Runtime-Config.md §3.6, [`crate::listeners::origin`]).
    pub listener: Option<String>,
    /// When its head came, epoch millis: when this was made, which the host does before it reads the body. Which session
    /// the request belongs to is decided by it ([`crate::user::session::bind_request`]).
    pub arrived_at: i64,
}

impl WebRequest {
    /// `GET` with an empty body. Headers are stored under lowercase names.
    pub fn new(method: impl Into<String>, path: impl Into<String>) -> Self {
        Self {
            method: method.into(),
            path: path.into(),
            https: false,
            headers: BTreeMap::new(),
            query: Vec::new(),
            raw_query: None,
            body: Vec::new(),
            multipart: None,
            peer_ip: String::new(),
            session_cookie: None,
            visitor_cookie: None,
            via: RequestVia::Direct,
            listener: None,
            arrived_at: crate::user::now_millis(),
        }
    }

    /// Header value. The lookup lowercases `name`.
    pub fn header(&self, name: &str) -> Option<&str> {
        self.headers.get(&name.to_ascii_lowercase()).map(String::as_str)
    }

    pub fn set_header(&mut self, name: impl Into<String>, value: impl Into<String>) {
        self.headers.insert(name.into().to_ascii_lowercase(), value.into());
    }
}

/// Session, visitor, and username for one HTTP log entry. Not response headers.
#[derive(Clone, Debug, Default)]
pub struct HttpLogIdentity {
    pub attributes: crate::entity::document::Document,
    pub user_id: Option<String>,
    pub visit_id: Option<String>,
    pub session: Option<String>,
    pub visitor_id: Option<String>,
    pub remote_user: Option<String>,
}

/// One HTTP response. Repeated names are separate headers, so `Set-Cookie` can appear twice. A large body is a
/// [`ResponseStream`] the host reads a window at a time as the client takes it, and `body` is empty.
#[derive(Clone, Debug)]
pub struct WebResponse {
    pub status: u16,
    pub headers: Vec<(String, String)>,
    pub body: Vec<u8>,
    pub stream: Option<ResponseStream>,
    /// Filled while the session is still bound. Empty when the request never bound one.
    pub http_log: HttpLogIdentity,
    /// The answer is a file under a screen, the same for whoever asks ([`mark_static_file`]).
    pub static_file: bool,
}

/// `length` bytes of `source` from `offset`: the body of a response too large to hold.
#[derive(Clone)]
pub struct ResponseStream {
    pub source: std::sync::Arc<dyn crate::resource::source::ByteSource>,
    pub offset: u64,
    /// [`ResponseStream::UNKNOWN_LENGTH`] reads until the source has no more.
    pub length: u64,
}

impl ResponseStream {
    /// The length of a stream that ends when its source does, such as a proxied body sent in chunks.
    pub const UNKNOWN_LENGTH: u64 = u64::MAX;
}

impl std::fmt::Debug for ResponseStream {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("ResponseStream")
            .field("offset", &self.offset)
            .field("length", &self.length)
            .finish()
    }
}

impl WebResponse {
    pub fn new(status: u16, body: impl Into<Vec<u8>>) -> Self {
        Self {
            status,
            headers: Vec::new(),
            body: body.into(),
            stream: None,
            http_log: HttpLogIdentity::default(),
            static_file: false,
        }
    }

    /// The length of the body, streamed or not.
    pub fn body_len(&self) -> u64 {
        self.stream
            .as_ref()
            .map_or(self.body.len() as u64, |stream| stream.length)
    }

    pub fn header(&self, name: &str) -> Option<&str> {
        self.headers
            .iter()
            .find(|(key, _)| key.eq_ignore_ascii_case(name))
            .map(|(_, value)| value.as_str())
    }

    pub fn body_text(&self) -> String {
        String::from_utf8_lossy(&self.body).into_owned()
    }
}

struct WebSlot {
    parameters: BTreeMap<String, Value>,
    /// [`set_page_parameters`].
    page_parameters: Vec<(String, String)>,
    /// [`set_saved_names`].
    saved_names: BTreeSet<String>,
    /// [`own_page_parameter`].
    page_names: BTreeSet<String>,
    /// [`set_page_values`].
    page_values: Vec<(String, String)>,
    /// The parameters came as an address does, with no request to tell them from a body's ([`set_all_in_address`]).
    all_in_address: bool,
    /// Uploaded files by field name, and `_fileUploadList`.
    multipart: BTreeMap<String, Value>,
    /// What the last response saved for this page, taken from the session when first asked for.
    saved: Option<crate::user::session::SavedForPage>,
    /// The failed-submit inputs the last response saved, taken from the session when the request started.
    error_parameters: BTreeMap<String, String>,
    /// See [`shows_once`].
    once: bool,
    /// The `Host` header of the request.
    host: String,
    /// The full URL of the request and its `Referer`, for an artifact hit. Empty with no socket.
    request_url: String,
    /// `getRequestDetails`: the request line, scheme, remote address, and headers, for the System dashboard.
    request_details: String,
    /// The names in the URL query string, which `getSecureRequestParameters` leaves out.
    query_names: Vec<String>,
    /// The method and the conditional headers of the request, for a file response (`sendResourceResponse`).
    conditional: crate::screen::static_files::Conditional,
    /// [`client_ip`] of the request, for the login `ipAllowed` check.
    client_ip: String,
    /// The first locale of the request's `Accept-Language`, as Java's `request.getLocale()`.
    locale: Option<String>,
    /// Scheme, host, and context path that links start with. Empty for a path-only link.
    base_url: String,
    /// The path a screen link starts with after the base, under the render's root: a token route's `/<name>/<token>`
    /// while its screen renders ([`set_link_prefix`]), else empty.
    link_prefix: String,
    /// Whether the request came over https; None with no request, as for a render from a job.
    secure: Option<bool>,
    /// The request itself and its raw body, for a web script's `request` ([`set_request`]). None with no socket.
    request: Option<std::sync::Arc<WebRequest>>,
    request_body: bytes::Bytes,
    /// The servlet API's request attributes: what a filter leaves for the servlet after it.
    attributes: BTreeMap<String, Value>,
    /// The servlet path and path info of the servlet the request went to ([`servlet::Match`]).
    servlet_path: String,
    path_info: Option<String>,
    /// The request path, Java's `getPathInfo`, for `sendError`.
    path: String,
    /// The `Accept` header, for `sendError`.
    accept: String,
    sent: bool,
    /// Whether the body was written through [`write_bytes`], which may go on writing after it committed.
    writing: bool,
    status: u16,
    headers: Vec<(String, String)>,
    body: Vec<u8>,
    stream: Option<ResponseStream>,
    /// [`mark_static_file`].
    static_file: bool,
    /// [`note_page_transition`].
    page_transition: bool,
    /// The user preferences this request set, by key (`None` removed), which the response tells the client
    /// (`X-Moqui-Preferences`, [`take_changed_preferences`]).
    changed_preferences: BTreeMap<String, Option<String>>,
    /// The sink the host offered, for a response sent as it is written ([`stream`]). None keeps the response whole.
    streaming: Option<stream::Streaming>,
}

/// Puts back the thread-local web slot that was there before the install, or clears it when there was
/// none, including when a panic unwinds. A render started from inside another render keeps the outer
/// one's slot this way.
pub struct WebGuard {
    previous: Option<WebSlot>,
}

impl Drop for WebGuard {
    fn drop(&mut self) {
        let previous = self.previous.take();
        WEB.with(|slot| *slot.borrow_mut() = previous);
    }
}

/// Install the parameter map for this request. A second install replaces the first.
pub fn install(parameters: BTreeMap<String, Value>) -> WebGuard {
    install_with(parameters, String::new())
}

/// [`install`] with the base URL a screen render builds links from. A `makeRender` with no socket
/// fills the slot this way: the parameter map and base URL here, the session map on the session,
/// and the output writer is the slot's body (see [`start_output`] and [`write_output`]).
pub(crate) fn install_with(parameters: BTreeMap<String, Value>, base_url: String) -> WebGuard {
    let previous = WEB.with(|slot| {
        slot.borrow_mut().replace(WebSlot {
            parameters,
            page_parameters: Vec::new(),
            saved_names: BTreeSet::new(),
            page_names: BTreeSet::new(),
            page_values: Vec::new(),
            all_in_address: false,
            multipart: BTreeMap::new(),
            saved: None,
            error_parameters: BTreeMap::new(),
            once: false,
            host: String::new(),
            request_url: String::new(),
            request_details: String::new(),
            query_names: Vec::new(),
            conditional: Default::default(),
            client_ip: String::new(),
            locale: None,
            base_url,
            link_prefix: String::new(),
            secure: None,
            request: None,
            request_body: bytes::Bytes::new(),
            attributes: BTreeMap::new(),
            servlet_path: String::new(),
            path_info: None,
            path: String::new(),
            accept: String::new(),
            changed_preferences: BTreeMap::new(),
            sent: false,
            writing: false,
            status: 200,
            headers: Vec::new(),
            body: Vec::new(),
            stream: None,
            static_file: false,
            page_transition: false,
            streaming: None,
        })
    });
    WebGuard { previous }
}

/// One request parameter, without copying the others.
pub(crate) fn parameter(name: &str) -> Option<Value> {
    WEB.with(|slot| slot.borrow().as_ref().and_then(|web| web.parameters.get(name).cloned()))
}

/// Set a request parameter the request named elsewhere than in its query or body: a page parameter of its header.
pub(crate) fn set_parameter(name: &str, value: Value) {
    WEB.with(|slot| {
        if let Some(web) = slot.borrow_mut().as_mut() {
            web.parameters.insert(name.to_string(), value);
        }
    });
}

/// Keep the page parameters the request's header names (`screen/root_parameters.rs`), for [`page_parameter`].
pub(crate) fn set_page_parameters(named: Vec<(String, String)>) {
    WEB.with(|slot| {
        if let Some(web) = slot.borrow_mut().as_mut() {
            web.page_parameters = named;
        }
    });
}

/// The value the request's header names for a page parameter.
pub(crate) fn page_parameter(name: &str) -> Option<String> {
    WEB.with(|slot| {
        slot.borrow().as_ref().and_then(|web| {
            web.page_parameters
                .iter()
                .find(|(given, _)| given == name)
                .map(|(_, value)| value.clone())
        })
    })
}

/// All the request's header names of the page parameters, in one order whatever the header's, for a key.
pub(crate) fn named_page_parameters() -> String {
    WEB.with(|slot| {
        let slot = slot.borrow();
        let Some(web) = slot.as_ref() else {
            return String::new();
        };
        let mut named: Vec<String> = web
            .page_parameters
            .iter()
            .map(|(name, value)| format!("{name}={value}"))
            .collect();
        named.sort();
        named.join("\u{1}")
    })
}

/// Keep the names of the parameters the request does not have itself: the last response of its session saved them, which
/// may be one of another tab.
pub(crate) fn set_saved_names(names: BTreeSet<String>) {
    WEB.with(|slot| {
        if let Some(web) = slot.borrow_mut().as_mut() {
            web.saved_names = names;
        }
    });
}

/// Take `name` as a page parameter (`screen/root_parameters.rs`), which the session never keeps for a request: a value of
/// it the last response saved is dropped, and this one saves none ([`is_page_parameter`]). Whether there was such a value.
pub(crate) fn own_page_parameter(name: &str) -> bool {
    WEB.with(|slot| {
        let mut slot = slot.borrow_mut();
        let Some(web) = slot.as_mut() else {
            return false;
        };
        web.page_names.insert(name.to_string());
        web.error_parameters.remove(name);
        let saved = web.saved_names.contains(name);
        if saved {
            web.parameters.remove(name);
        }
        saved
    })
}

/// Whether the request's screens declare `name` as a page parameter ([`own_page_parameter`]).
pub(crate) fn is_page_parameter(name: &str) -> bool {
    WEB.with(|slot| slot.borrow().as_ref().is_some_and(|web| web.page_names.contains(name)))
}

/// Keep what the page a row's link was on says of itself (`screen/page_values.rs`), for [`page_value`].
pub(crate) fn set_page_values(values: Vec<(String, String)>) {
    WEB.with(|slot| {
        if let Some(web) = slot.borrow_mut().as_mut() {
            web.page_values = values;
        }
    });
}

/// The page's own value of `name` as a row's link sent it: empty for none, `None` when the link said nothing of it.
pub(crate) fn page_value(name: &str) -> Option<String> {
    WEB.with(|slot| {
        slot.borrow().as_ref().and_then(|web| {
            web.page_values
                .iter()
                .find(|(given, _)| given == name)
                .map(|(_, value)| value.clone())
        })
    })
}

/// Take all the parameters as the address's: a render with no socket that is not a post.
pub(crate) fn set_all_in_address() {
    WEB.with(|slot| {
        if let Some(web) = slot.borrow_mut().as_mut() {
            web.all_in_address = true;
        }
    });
}

/// The request's parameter `name` when its address named it, in the query or in the header of the page parameters. One that
/// came in a body, or that the session or a device's registration gave, is none: it is in no address.
pub(crate) fn address_parameter(name: &str) -> Option<Value> {
    let found = WEB.with(|slot| {
        let slot = slot.borrow();
        let web = slot.as_ref()?;
        if web.all_in_address {
            return web.parameters.get(name).cloned();
        }
        // from the query itself: in the parameters a form body's value of the same name is with it
        let query = web.request.as_ref()?.query.iter();
        pairs_to_parameters(query.filter(|(given, _)| given == name).cloned().collect()).remove(name)
    });
    found.or_else(|| page_parameter(name).map(Value::String))
}

pub fn parameters() -> BTreeMap<String, Value> {
    WEB.with(|slot| {
        slot.borrow()
            .as_ref()
            .map(|web| web.parameters.clone())
            .unwrap_or_default()
    })
}

/// Keep the uploaded files of this request for `ec.web.multiPartParameters`.
pub(crate) fn set_multipart(files: BTreeMap<String, Value>) {
    WEB.with(|slot| {
        if let Some(web) = slot.borrow_mut().as_mut() {
            web.multipart = files;
        }
    });
}

/// The messages, errors and failed-submit parameters the last response saved, which this page shows. The
/// session gives them up the first time they are asked for in a request.
pub(crate) fn saved_for_page() -> crate::user::session::SavedForPage {
    let loaded = WEB.with(|slot| slot.borrow().as_ref().and_then(|web| web.saved.clone()));
    if let Some(saved) = loaded {
        return saved;
    }
    let mut taken = crate::user::session::take_saved_for_page();
    if crate::watch::check::checking() {
        // what was typed into a form that was refused is for the page after it, not for a look of another
        taken.error_parameters.clear();
    }
    WEB.with(|slot| {
        if let Some(web) = slot.borrow_mut().as_mut() {
            if taken.error_parameters.is_empty() {
                taken.error_parameters = web.error_parameters.clone();
            }
            web.saved = Some(taken.clone());
        }
    });
    if !taken.is_empty() {
        crate::watch::note_once();
    }
    taken
}

/// Note that the last response saved parameters for this request.
pub(crate) fn set_once(once: bool) {
    WEB.with(|slot| {
        if let Some(web) = slot.borrow_mut().as_mut() {
            web.once = once;
        }
    });
}

/// Whether this request has what the last response saved for it, which the same request would not have again.
pub(crate) fn shows_once() -> bool {
    WEB.with(|slot| slot.borrow().as_ref().is_some_and(|web| web.once))
}

/// Keep the failed-submit inputs this request took from the session when it started
/// ([`crate::user::session::take_error_parameters`]) for the form that asks for them.
pub(crate) fn set_error_parameters(parameters: BTreeMap<String, String>) {
    WEB.with(|slot| {
        if let Some(web) = slot.borrow_mut().as_mut() {
            web.error_parameters = parameters;
        }
    });
}

/// Lower-case hex of the time this process first asked, so every link made in one run shares it.
pub(crate) fn resource_distinct_value() -> String {
    static START: std::sync::OnceLock<String> = std::sync::OnceLock::new();
    START
        .get_or_init(|| {
            let millis = std::time::SystemTime::now()
                .duration_since(std::time::UNIX_EPOCH)
                .map_or(0, |elapsed| elapsed.as_millis());
            format!("{millis:x}")
        })
        .clone()
}

/// The conditional and range headers of a request ([`crate::screen::static_files::Conditional`]) a file answer reads, for
/// a request the host did not serve: a screen test's render with its own headers.
pub(crate) fn set_conditional(request: &WebRequest) {
    WEB.with(|slot| {
        if let Some(web) = slot.borrow_mut().as_mut() {
            web.conditional = crate::screen::static_files::Conditional::of(request);
        }
    });
}

pub(crate) fn set_host(host: &str) {
    WEB.with(|slot| {
        if let Some(web) = slot.borrow_mut().as_mut() {
            web.host = host.to_string();
        }
    });
}

/// The full URL of a request for the visit and the request details, Java's `getRequestUrl`: the scheme, the host, its
/// port unless it is 80 or 443, the path, and the query string as the client sent it. Without the raw query (a request
/// the host did not make) the pairs are encoded again.
fn full_url(request: &WebRequest) -> String {
    let host = request.header("host").unwrap_or("localhost");
    let scheme = if request.https { "https" } else { "http" };
    let name = host_without_port(host);
    let port = host
        .strip_prefix(name)
        .and_then(|rest| rest.strip_prefix(':'))
        .filter(|port| !port.is_empty() && *port != "80" && *port != "443");
    let mut url = match port {
        Some(port) => format!("{scheme}://{name}:{port}{}", request.path),
        None => format!("{scheme}://{name}{}", request.path),
    };
    let query = match &request.raw_query {
        Some(raw) => raw.clone(),
        None => request
            .query
            .iter()
            .map(|(name, value)| {
                format!(
                    "{}={}",
                    moqui_lib::string::url_encode(name),
                    moqui_lib::string::url_encode(value)
                )
            })
            .collect::<Vec<_>>()
            .join("&"),
    };
    if !query.is_empty() {
        url.push('?');
        url.push_str(&query);
    }
    url
}

/// What a Visit this request starts records of it (`user::session::create_visit`).
pub(crate) fn visit_request(request: &WebRequest) -> crate::user::session::VisitRequest {
    let locale = request
        .header("accept-language")
        .and_then(|header| header.split(',').next())
        .map(|tag| tag.split(';').next().unwrap_or("").trim().replace('-', "_"))
        .filter(|tag| !tag.is_empty() && tag != "*")
        .unwrap_or_default();
    crate::user::session::VisitRequest {
        url: full_url(request),
        referrer: request.header("referer").unwrap_or("").to_string(),
        user_agent: request.header("user-agent").unwrap_or("").to_string(),
        locale,
        client_ip: client_ip(request),
    }
}

pub fn set_request_info(request: &WebRequest) {
    let scheme = if request.https { "https" } else { "http" };
    let url = full_url(request);
    let mut details = format!(
        "Request: {} {url}\nScheme: {scheme}, Secure? {}\nRemote: {}\n",
        request.method, request.https, request.peer_ip
    );
    for (name, value) in &request.headers {
        // The credentials a header carries are not shown.
        let shown = if name == "authorization" || name == "cookie" {
            "(hidden)"
        } else {
            value.as_str()
        };
        details.push_str(&format!("Header: {name} = [{shown}]\n"));
    }
    WEB.with(|slot| {
        if let Some(web) = slot.borrow_mut().as_mut() {
            web.request_url = url;
            web.secure = Some(request.https);
            web.path = request.path.clone();
            web.accept = request.header("accept").unwrap_or("").to_string();
            web.request_details = details;
            web.query_names = request.query.iter().map(|(name, _)| name.clone()).collect();
            web.client_ip = client_ip(request);
            web.conditional = crate::screen::static_files::Conditional::of(request);
        }
    });
}

/// Java `getClientIp`: the [`client_ip`] of the current request. Empty with no request.
pub(crate) fn current_client_ip() -> String {
    WEB.with(|slot| {
        slot.borrow()
            .as_ref()
            .map_or_else(String::new, |web| web.client_ip.clone())
    })
}

/// `getSecureRequestParameters`: the parameters that did not come in the URL query string (the body, a multipart
/// part), so a value that must not be in a link, such as the SQL runner's statement, is not read from one.
pub(crate) fn secure_parameters() -> BTreeMap<String, Value> {
    WEB.with(|slot| {
        slot.borrow().as_ref().map_or_else(BTreeMap::new, |web| {
            web.parameters
                .iter()
                .filter(|(name, _)| !web.query_names.contains(name))
                .map(|(name, value)| (name.clone(), value.clone()))
                .collect()
        })
    })
}

/// The text [`set_request_info`] kept, with the parameters. Empty with no request. A credential or other secret
/// parameter (the names a hit row leaves out) is not listed.
pub(crate) fn request_details() -> String {
    WEB.with(|slot| {
        slot.borrow().as_ref().map_or_else(String::new, |web| {
            let mut text = web.request_details.clone();
            for (name, value) in &web.parameters {
                if crate::context::secret_parameter(name) {
                    continue;
                }
                text.push_str(&format!(
                    "Parameter: {name} = {}\n",
                    moqui_lib::object::to_plain_string(value)
                ));
            }
            text
        })
    })
}

/// The URL [`set_request_info`] kept. None with no request, or for a render with no socket.
pub fn request_url() -> Option<String> {
    WEB.with(|slot| slot.borrow().as_ref().map(|web| web.request_url.clone()))
        .filter(|url| !url.is_empty())
}

/// Keep the request's preferred locale from its `Accept-Language` header, such as `de-DE,de;q=0.9` as `de_DE`.
pub(crate) fn set_request_locale(accept_language: Option<&str>) {
    let locale = accept_language.and_then(|header| {
        header
            .split(',')
            .map(|part| part.split(';').next().unwrap_or("").trim())
            .find(|tag| !tag.is_empty() && *tag != "*")
            .map(|tag| tag.replace('-', "_"))
    });
    WEB.with(|slot| {
        if let Some(web) = slot.borrow_mut().as_mut() {
            web.locale = locale;
        }
    });
}

/// The request's preferred locale, when a request is in progress and named one.
pub(crate) fn request_locale() -> Option<String> {
    WEB.with(|slot| slot.borrow().as_ref().and_then(|web| web.locale.clone()))
}

/// The host name the request was for, with the port when asked.
pub(crate) fn host_name(with_port: bool) -> String {
    let host = WEB.with(|slot| slot.borrow().as_ref().map(|web| web.host.clone()).unwrap_or_default());
    if with_port {
        return host;
    }
    match host.rsplit_once(':') {
        Some((name, port)) if port.chars().all(|ch| ch.is_ascii_digit()) => name.to_string(),
        _ => host,
    }
}

pub fn multipart_parameters() -> BTreeMap<String, Value> {
    WEB.with(|slot| {
        slot.borrow()
            .as_ref()
            .map(|web| web.multipart.clone())
            .unwrap_or_default()
    })
}

/// Java's `WebUtilities.isSameOriginRedirect`: a path on this server, or an http(s) URL whose host is
/// `configured_host` (else the webapp `http-host`). An empty host refuses every absolute URL. Scripts, `//`
/// URLs, user info, and control characters are refused. The request `Host` header is not a configured host:
/// the client chooses it.
pub(crate) fn is_same_origin_redirect(url: &str, configured_host: Option<&str>) -> bool {
    let url = url.trim();
    if url.is_empty() || url.contains('\\') || url.chars().any(|ch| (ch as u32) < 32 || ch as u32 == 127) {
        return false;
    }
    let lower = url.to_ascii_lowercase();
    if lower.starts_with("javascript:")
        || lower.starts_with("data:")
        || lower.starts_with("vbscript:")
        || url.starts_with("//")
    {
        return false;
    }
    if url.starts_with('/') {
        return true;
    }
    // read as a browser reads it, by the parser every outbound call uses (OWASP ASVS 1.5.3)
    let Some(parts) = moqui_lib::net::url_parts(url) else {
        return false;
    };
    if !matches!(parts.scheme.as_str(), "http" | "https") || parts.user_info.is_some() {
        return false;
    }
    let configured = configured_host.map_or_else(configured_webapp_host, str::to_string);
    let configured = host_without_port(configured.trim())
        .trim_start_matches('[')
        .trim_end_matches(']')
        .to_string();
    parts
        .host
        .is_some_and(|host| !configured.is_empty() && host.eq_ignore_ascii_case(&configured))
}

/// Keep the request and its raw body for a web script's `request`. The parsed parameters are already in the slot.
pub(crate) fn set_request(request: std::sync::Arc<WebRequest>, body: bytes::Bytes) {
    WEB.with(|slot| {
        if let Some(web) = slot.borrow_mut().as_mut() {
            web.request = Some(request);
            web.request_body = body;
        }
    });
}

/// The request of this thread's web slot, None with no socket.
/// Whether another site started `request`, as a link or a redirect on another site makes a browser send a top-level GET
/// with its `SameSite=Lax` cookie: `Sec-Fetch-Site` is not `same-origin` or `none` (typed in, a bookmark), or, from a
/// browser that sends no `Sec-Fetch-Site`, the `Referer` names another host. A request with neither, as a client that is
/// not a browser sends, is not (plans/archive/Security-Review.md SEC-WEB-04). A state change on a GET is refused when this
/// holds.
pub fn started_by_another_site(request: &WebRequest) -> bool {
    if let Some(site) = request
        .header("sec-fetch-site")
        .map(str::trim)
        .filter(|site| !site.is_empty())
    {
        return !site.eq_ignore_ascii_case("same-origin") && !site.eq_ignore_ascii_case("none");
    }
    let Some(referer) = request
        .header("referer")
        .map(str::trim)
        .filter(|referer| !referer.is_empty())
    else {
        return false;
    };
    let referer_host = referer
        .split_once("://")
        .map_or("", |(_, rest)| rest.split(['/', '?', '#']).next().unwrap_or(""));
    let host = request.header("host").unwrap_or("").trim();
    referer_host.is_empty() || host.is_empty() || !referer_host.eq_ignore_ascii_case(host)
}

/// Whether another site may have started `request`: [`started_by_another_site`], or nothing says who did over plain http,
/// where a browser sends no `Sec-Fetch-Site` and a site can keep it from sending a `Referer`. For a start that can ask the
/// user instead: a client that is not a browser, and an address typed in, look the same.
pub fn may_be_another_sites(request: &WebRequest) -> bool {
    let silent = ["sec-fetch-site", "referer"]
        .iter()
        .all(|name| request.header(name).is_none_or(|value| value.trim().is_empty()));
    started_by_another_site(request) || (silent && !request.https)
}

/// Whether the browser loads `request` as a part of a page, not a page or the page's own fetch: `Sec-Fetch-Dest` is
/// there and is not `document`, `iframe`, `frame` or `empty` (an image, a script, a style, a font, media, a worker);
/// from a browser that sends no `Sec-Fetch-Dest`, an `Accept` that names an image, style, media or font type and not
/// `text/html`. An image in a stored text (a note, a message, a page) is a same-origin GET with the reader's session,
/// which [`started_by_another_site`] does not catch (plans/archive/Security-Review-Medium.md SEC-CLI-82). A request with
/// neither header, as a client that is not a browser sends, is not.
pub fn loaded_as_subresource(request: &WebRequest) -> bool {
    if let Some(dest) = fetch_dest(request) {
        return !["document", "iframe", "frame", "empty"]
            .iter()
            .any(|page| dest.eq_ignore_ascii_case(page));
    }
    let accept = request.header("accept").unwrap_or("").to_ascii_lowercase();
    !accept.contains("text/html")
        && ["image/", "text/css", "video/", "audio/", "font/"]
            .iter()
            .any(|kind| accept.contains(kind))
}

/// The request's `Sec-Fetch-Dest`, when it sent one.
pub fn fetch_dest(request: &WebRequest) -> Option<&str> {
    request
        .header("sec-fetch-dest")
        .map(str::trim)
        .filter(|dest| !dest.is_empty())
}

/// Whether `request` carries this session's token: in `parameter` (the request's `moquiSessionToken`), else in an
/// `X-CSRF-Token`, `moquiSessionToken` or `SessionToken` header. False with no session token.
pub fn session_token_presented(request: &WebRequest, parameter: &str) -> bool {
    let Ok(expected) = crate::user::csrf_token() else {
        return false;
    };
    if expected.is_empty() {
        return false;
    }
    let presented = if parameter.is_empty() {
        ["moquisessiontoken", "sessiontoken", "x-csrf-token"]
            .iter()
            .find_map(|name| request.header(name).filter(|text| !text.is_empty()))
            .unwrap_or("")
    } else {
        parameter
    };
    !presented.is_empty() && moqui_lib::codec::constant_time_eq(presented.as_bytes(), expected.as_bytes())
}

/// Whether a state change on a GET is refused for `request`: another site started it ([`started_by_another_site`]),
/// or the browser loads it as a part of a page ([`loaded_as_subresource`]).
pub fn get_write_refused(request: &WebRequest) -> bool {
    started_by_another_site(request) || loaded_as_subresource(request)
}

pub fn current_request() -> Option<std::sync::Arc<WebRequest>> {
    WEB.with(|slot| slot.borrow().as_ref().and_then(|web| web.request.clone()))
}

/// How long ago, in millis, the head of the request came when its body is multipart: an upload may take minutes to arrive
/// after the user sent it. 0 for any other request, and with none.
pub(crate) fn upload_millis() -> i64 {
    current_request()
        .filter(|request| request.multipart.is_some())
        .map_or(0, |request| (crate::user::now_millis() - request.arrived_at).max(0))
}

/// The raw body of the request, empty with none or for a multipart body (read as it arrived, files spooled).
pub(crate) fn request_body() -> bytes::Bytes {
    WEB.with(|slot| {
        slot.borrow()
            .as_ref()
            .map(|web| web.request_body.clone())
            .unwrap_or_default()
    })
}

/// The servlet path and path info of the servlet the request went to.
pub(crate) fn set_servlet_match(servlet_path: &str, path_info: Option<&str>) {
    WEB.with(|slot| {
        if let Some(web) = slot.borrow_mut().as_mut() {
            web.servlet_path = servlet_path.to_string();
            web.path_info = path_info.map(str::to_string);
        }
    });
}

pub(crate) fn servlet_match() -> (String, Option<String>) {
    WEB.with(|slot| {
        slot.borrow()
            .as_ref()
            .map(|web| (web.servlet_path.clone(), web.path_info.clone()))
            .unwrap_or_default()
    })
}

/// A request attribute; None when unset.
pub(crate) fn attribute(name: &str) -> Option<Value> {
    WEB.with(|slot| slot.borrow().as_ref().and_then(|web| web.attributes.get(name).cloned()))
}

/// Set a request attribute, or remove it with None.
pub(crate) fn set_attribute(name: &str, value: Option<Value>) {
    WEB.with(|slot| {
        if let Some(web) = slot.borrow_mut().as_mut() {
            match value {
                Some(value) => web.attributes.insert(name.to_string(), value),
                None => web.attributes.remove(name),
            };
        }
    });
}

pub(crate) fn attribute_names() -> Vec<String> {
    WEB.with(|slot| {
        slot.borrow()
            .as_ref()
            .map(|web| web.attributes.keys().cloned().collect())
            .unwrap_or_default()
    })
}

/// The servlet API's `setStatus`: the status of the response still to be written; a written one is left alone.
pub(crate) fn set_status(status: u16) {
    WEB.with(|slot| {
        if let Some(web) = slot.borrow_mut().as_mut() {
            if !web.sent {
                web.status = status;
            }
        }
    });
}

/// The answer of a page whose path screen failed in place ([`crate::screen::render::note_path_failure`]): `status`
/// and `Cache-Control: no-store`, while the response is held. A response already committed to the client keeps the head
/// it sent, its body with the error text in place; a status of 400 or more the screen set itself stays.
pub(crate) fn fail_held_response(status: u16) {
    WEB.with(|slot| {
        if let Some(web) = slot.borrow_mut().as_mut() {
            if web.stream.is_some() || web.streaming.as_ref().is_some_and(stream::Streaming::is_committed) {
                return;
            }
            if web.status < 400 {
                web.status = status;
            }
            web.headers
                .retain(|(key, _)| !key.eq_ignore_ascii_case("cache-control"));
            web.headers.push(("Cache-Control".to_string(), "no-store".to_string()));
        }
    });
}

/// The servlet API's `setHeader`: replace every value of `name`, or remove them with None.
pub(crate) fn set_header(name: &str, value: Option<&str>) {
    WEB.with(|slot| {
        if let Some(web) = slot.borrow_mut().as_mut() {
            if head_sent(web, name) {
                return;
            }
            web.headers.retain(|(key, _)| !key.eq_ignore_ascii_case(name));
            if let Some(value) = value {
                web.headers.push((name.to_string(), value.to_string()));
            }
        }
    });
}

/// The values of the response header `name` so far.
pub(crate) fn response_header_values(name: &str) -> Vec<String> {
    WEB.with(|slot| {
        slot.borrow()
            .as_ref()
            .map(|web| {
                web.headers
                    .iter()
                    .filter(|(key, _)| key.eq_ignore_ascii_case(name))
                    .map(|(_, value)| value.clone())
                    .collect()
            })
            .unwrap_or_default()
    })
}

/// The names of the response headers so far, each once.
pub(crate) fn response_header_names() -> Vec<String> {
    WEB.with(|slot| {
        let mut names: Vec<String> = Vec::new();
        if let Some(web) = slot.borrow().as_ref() {
            for (name, _) in &web.headers {
                if !names.iter().any(|known| known.eq_ignore_ascii_case(name)) {
                    names.push(name.clone());
                }
            }
        }
        names
    })
}

/// The servlet API's writer: append bytes to the body and commit the response, its status and headers as they are.
/// Nothing is written after a response another way sent (an error, a redirect, a stream).
pub(crate) fn write_bytes(bytes: &[u8]) {
    let written = WEB.with(|slot| {
        if let Some(web) = slot.borrow_mut().as_mut() {
            if web.stream.is_some() || (web.sent && !web.writing) {
                return stream::Written::Done(true);
            }
            web.sent = true;
            web.writing = true;
            stream::write(web, bytes)
        } else {
            stream::Written::Done(true)
        }
    });
    if matches!(written, stream::Written::Commit) {
        stream::commit();
    }
}

/// The answer is a file under a screen (a script, a style, a font, an image of the application), the same for whoever
/// asks: `WebResponse::static_file` of the request's response.
pub(crate) fn mark_static_file() {
    WEB.with(|slot| {
        if let Some(web) = slot.borrow_mut().as_mut() {
            web.static_file = true;
        }
    });
}

/// Whether what answers this request is a page's transition, which a person reads, so that its refusals are written in
/// words with their codes beside them ([`refusal_codes`]); not a REST call and not an agent's.
pub(crate) fn note_page_transition(page: bool) {
    WEB.with(|slot| {
        if let Some(web) = slot.borrow_mut().as_mut() {
            web.page_transition = page;
        }
    });
}

/// See [`note_page_transition`].
pub(crate) fn page_transition() -> bool {
    WEB.with(|slot| slot.borrow().as_ref().is_some_and(|web| web.page_transition))
}

/// `text` as this answer tells it: in words, without refusal codes, when a page's transition answers.
pub(crate) fn told(text: String) -> String {
    if page_transition() {
        refusal_codes::in_words(&text)
    } else {
        text
    }
}

/// [`told`] of all the errors of the request: one that only says the others again is left out, and a page's transition has
/// those whose codes name a field apart.
pub(crate) fn told_errors(errors: Vec<String>) -> (Vec<String>, Vec<crate::context::ValidationError>) {
    if page_transition() {
        refusal_codes::errors_by_field(&errors)
    } else {
        (errors, Vec::new())
    }
}

/// Whether the request was answered with a file under a screen.
pub(crate) fn static_file() -> bool {
    WEB.with(|slot| slot.borrow().as_ref().is_some_and(|web| web.static_file))
}

/// Put a whole response in the slot, as the screen servlet made it, for the filters around it to see and change.
pub(crate) fn put_response(response: WebResponse) {
    WEB.with(|slot| {
        if let Some(web) = slot.borrow_mut().as_mut() {
            web.sent = true;
            web.status = response.status;
            web.headers = response.headers;
            web.body = response.body;
            web.stream = response.stream;
        }
    });
}

/// The response the slot holds, its status 200 when nothing set one.
pub(crate) fn take_response() -> WebResponse {
    let stream = take_stream();
    let (status, headers, body, _) = take_output();
    WebResponse {
        status,
        headers,
        body,
        stream,
        http_log: HttpLogIdentity::default(),
        static_file: false,
    }
}

/// Whether the request came over https, None with no request (a job, a render from a script).
pub(crate) fn request_secure() -> Option<bool> {
    WEB.with(|slot| slot.borrow().as_ref().and_then(|web| web.secure))
}

/// Java's `WebFacadeImpl.getWebappRootUrl`: empty, as the context path, when a path-only link will do, which is in a
/// request whose security matches `use_encryption`; otherwise the scheme and host. Those are the render's base URL
/// when it has one (an email, a render with no socket), else the conf `webapp`'s host and port. The request's `Host`
/// header, which the sender of the request picks (Parity-Diffs P8-08), is used only when a `root-screen` of the
/// webapp that does not refuse the framework's routes names that host (a site of its own, plans/archive/Edge-Node2.md §4.2;
/// [`crate::screen::info::link_host`]): the link keeps the request's site, with the conf's scheme and port. Outside a
/// request it is always the conf's.
pub fn webapp_root_url(webapp_name: &str, require_full_url: bool, use_encryption: Option<bool>) -> String {
    let secure = request_secure();
    let require_encryption = use_encryption.unwrap_or(secure.unwrap_or(false));
    if !require_full_url && secure == Some(require_encryption) {
        return String::new();
    }
    let base = base_url();
    if base.starts_with("http://") || base.starts_with("https://") {
        return base.trim_end_matches('/').to_string();
    }
    let https = require_encryption || secure == Some(true);
    // outside a request, with no scheme asked for: the conf's links, https when it says so or its listeners take only
    // https (ExecutionContextFactory::webapp_link_https, plans/archive/Runtime-Config.md §3.9)
    let asked = if secure.is_none() && use_encryption.is_none() {
        None
    } else {
        Some(https)
    };
    ExecutionContext::with_current(|ec| {
        let conf = ec.factory().webapp_root_url_for(webapp_name, asked);
        if secure.is_none() {
            return conf;
        }
        // the one normalized value is both checked and written
        match crate::screen::info::link_host(ec.factory(), &host_name(true), webapp_name) {
            Some(host) => with_host(&conf, &host),
            None => conf,
        }
    })
    .unwrap_or_default()
}

/// `url` (`scheme://host[:port]`) with its host replaced by `host`.
fn with_host(url: &str, host: &str) -> String {
    let Some((scheme, authority)) = url.split_once("://") else {
        return url.to_string();
    };
    let port = match authority.rsplit_once(':') {
        Some((_, port)) if !authority.ends_with(']') && port.bytes().all(|byte| byte.is_ascii_digit()) => {
            format!(":{port}")
        }
        _ => String::new(),
    };
    format!("{scheme}://{host}{port}")
}

pub(crate) fn base_url() -> String {
    WEB.with(|slot| {
        slot.borrow()
            .as_ref()
            .map(|web| web.base_url.clone())
            .unwrap_or_default()
    })
}

/// The path a screen link starts with after the base ([`set_link_prefix`]); empty outside a token route.
pub(crate) fn link_prefix() -> String {
    WEB.with(|slot| {
        slot.borrow()
            .as_ref()
            .map(|web| web.link_prefix.clone())
            .unwrap_or_default()
    })
}

/// Puts back the link prefix [`set_link_prefix`] replaced.
pub(crate) struct LinkPrefixGuard {
    previous: Option<String>,
}

impl Drop for LinkPrefixGuard {
    fn drop(&mut self) {
        if let Some(previous) = self.previous.take() {
            WEB.with(|slot| {
                if let Some(web) = slot.borrow_mut().as_mut() {
                    web.link_prefix = previous;
                }
            });
        }
    }
}

/// Start the request's screen links, transition redirects and form actions with `prefix` (a token route's
/// `/<name>/<token>`, whose screen is the render's root) until the guard drops. A plain URL and a redirect to a path the
/// app wrote (`/Login`) are not prefixed. Without a web slot nothing changes.
pub(crate) fn set_link_prefix(prefix: &str) -> LinkPrefixGuard {
    let previous = WEB.with(|slot| {
        slot.borrow_mut()
            .as_mut()
            .map(|web| std::mem::replace(&mut web.link_prefix, prefix.trim_end_matches('/').to_string()))
    });
    LinkPrefixGuard { previous }
}

/// Open the response body for a screen render: `Content-Type`, and an empty body that [`write_output`] appends to. The
/// status is the one the request has so far: 200, or what the screen's actions set before the output began
/// (`ec.web.response.setStatus`), as a servlet's writer commits the status it was given. A response something already
/// sent is left alone and `false` returns.
pub(crate) fn start_output(content_type: &str) -> bool {
    WEB.with(|slot| {
        let mut web = slot.borrow_mut();
        let Some(web) = web.as_mut() else {
            return false;
        };
        if web.sent {
            return false;
        }
        web.sent = true;
        web.headers.push(("Content-Type".to_string(), content_type.to_string()));
        true
    })
}

/// Take back a body [`start_output`] opened that has not gone to the client: what was written and its `Content-Type`
/// are dropped, so an error page can answer instead. False when the response committed, and nothing changes.
pub(crate) fn discard_output() -> bool {
    WEB.with(|slot| {
        let mut web = slot.borrow_mut();
        let Some(web) = web.as_mut() else {
            return false;
        };
        if web.streaming.as_ref().is_some_and(stream::Streaming::is_committed) {
            return false;
        }
        if web.sent {
            web.sent = false;
            web.body.clear();
            web.headers
                .retain(|(name, _)| !name.eq_ignore_ascii_case("content-type"));
        }
        true
    })
}

/// Append text to the open body, or send it when the response committed ([`stream`]). Nothing happens before
/// [`start_output`]. False when a committed response could not be sent (its client went away): the text was dropped.
pub(crate) fn write_output(text: &str) -> bool {
    let written = WEB.with(|slot| match slot.borrow_mut().as_mut() {
        Some(web) if web.sent => stream::write(web, text.as_bytes()),
        _ => stream::Written::Done(true),
    });
    match written {
        stream::Written::Done(sent) => sent,
        stream::Written::Commit => {
            stream::commit();
            !stream::failed()
        }
    }
}

/// Drop what was written to the body after its first `len` bytes ([`output_body_len`]).
pub(crate) fn truncate_output(len: usize) {
    WEB.with(|slot| {
        if let Some(web) = slot.borrow_mut().as_mut() {
            if rewound_after_commit(web) {
                return;
            }
            web.body.truncate(len);
        }
    });
}

/// Read the body so far. The closure must not write the response: the slot is borrowed while it runs.
pub(crate) fn with_body<R>(read: impl FnOnce(&[u8]) -> R) -> R {
    WEB.with(|slot| {
        let borrowed = slot.borrow();
        let bytes = borrowed.as_ref().map(|web| web.body.as_slice()).unwrap_or(b"");
        read(bytes)
    })
}

/// Replace the body from `start` to the end. Headers and the sent flag stay.
pub(crate) fn rewrite_tail(start: usize, bytes: &[u8]) {
    WEB.with(|slot| {
        if let Some(web) = slot.borrow_mut().as_mut() {
            if rewound_after_commit(web) {
                return;
            }
            let start = start.min(web.body.len());
            web.body.truncate(start);
            web.body.extend_from_slice(bytes);
        }
    });
}

/// Replace the whole body. Headers and the sent flag stay.
pub(crate) fn replace_body(body: Vec<u8>) {
    WEB.with(|slot| {
        if let Some(web) = slot.borrow_mut().as_mut() {
            if !rewound_after_commit(web) {
                web.body = body;
            }
        }
    });
}

/// Whether the body already went to the client, so it cannot be changed: a bug in the choice of what streams (only
/// html and text renders, which never rewind, are armed), logged, not a panic.
fn rewound_after_commit(web: &WebSlot) -> bool {
    let sent = web.streaming.as_ref().is_some_and(stream::Streaming::is_committed);
    if sent {
        tracing::error!("A response body was changed after it was sent; the change is dropped");
    }
    sent
}

/// Note a user preference this request set (`ec.user.setPreference`), for the response to tell the client. Nothing
/// outside a web request.
pub(crate) fn note_changed_preference(key: &str, value: Option<&str>) {
    WEB.with(|slot| {
        if let Some(web) = slot.borrow_mut().as_mut() {
            web.changed_preferences
                .insert(key.to_string(), value.map(str::to_string));
        }
    });
}

/// The user preferences this request set, taken: what the `X-Moqui-Preferences` header of the response carries.
pub(crate) fn take_changed_preferences() -> BTreeMap<String, Option<String>> {
    WEB.with(|slot| {
        slot.borrow_mut()
            .as_mut()
            .map(|web| std::mem::take(&mut web.changed_preferences))
            .unwrap_or_default()
    })
}

/// The `X-Moqui-Preferences` header value of `changed`: the JSON map of key to value (null for a removed one),
/// percent-encoded as `encodeURIComponent` encodes, so any text is a header value; the client reads it with
/// `decodeURIComponent` and applies each (`moqui.applyPreference`).
pub(crate) fn preferences_header(changed: &BTreeMap<String, Option<String>>) -> String {
    let json = serde_json::Value::Object(
        changed
            .iter()
            .map(|(key, value)| {
                (
                    key.clone(),
                    value
                        .as_ref()
                        .map_or(serde_json::Value::Null, |text| serde_json::Value::String(text.clone())),
                )
            })
            .collect(),
    )
    .to_string();
    let mut out = String::with_capacity(json.len() * 2);
    for byte in json.bytes() {
        if byte.is_ascii_alphanumeric() || b"-_.!~*'()".contains(&byte) {
            out.push(char::from(byte));
        } else {
            out.push_str(&format!("%{byte:02X}"));
        }
    }
    out
}

pub(crate) fn add_header(name: impl Into<String>, value: impl Into<String>) {
    let name = name.into();
    WEB.with(|slot| {
        if let Some(web) = slot.borrow_mut().as_mut() {
            if !head_sent(web, &name) {
                web.headers.push((name, value.into()));
            }
        }
    });
}

/// Whether the response's head already went to the client ([`stream`]), so a header `name` set now is dropped, as a
/// servlet's is once its response is committed.
fn head_sent(web: &WebSlot, name: &str) -> bool {
    let sent = web.streaming.as_ref().is_some_and(stream::Streaming::is_committed);
    if sent {
        tracing::warn!("The response header {name} was set after the response was sent; it is dropped");
    }
    sent
}

/// `application/json`.
///
/// As Java's `sendJsonResponseInternal`: a string is JSON text already and is sent as it is. Otherwise the messages
/// are added as `messages` (or make the whole response when there is none), the errors as `errors` unless the map
/// has its own or is a JSON-RPC answer, and the status is [`error_status`]'s: 400 for a refusal, 500 for a fault. A
/// page's transition tells its refusals in words, with their codes in `reasonCodes` ([`refusal_codes`]).
pub(crate) fn send_json_response(value: Value) {
    send_json_with_status(200, value);
}

/// [`send_json_response`] with the status it has where there is no error.
pub(crate) fn send_json_with_status(ok_status: u16, value: Value) {
    if let Value::String(text) = value {
        send_bytes(ok_status, "application/json", text.into_bytes());
        return;
    }
    let mut codes = page_transition().then(refusal_codes::Codes::default);
    let messages: Vec<String> = ExecutionContext::with_current(|ec| {
        let facade = ec.message();
        let told = facade
            .messages()
            .iter()
            .enumerate()
            .map(|(index, text)| match &mut codes {
                Some(codes) if refusal_codes::is_refusal_type(facade.message_type(index)) => codes.off(text),
                _ => text.clone(),
            });
        told.collect()
    })
    .unwrap_or_default();
    let mut value = value;
    if !messages.is_empty() {
        match &mut value {
            Value::Null => {
                value = Value::Map(indexmap::IndexMap::from_iter([(
                    "messages".to_string(),
                    Value::string(messages.join("\n")),
                )]));
            }
            Value::Map(map) if !map.contains_key("messages") => {
                map.insert("messages".to_string(), Value::string(messages.join("\n")));
            }
            _ => {}
        }
    }
    let errors = message_errors();
    let status = if errors.is_empty() {
        ok_status
    } else {
        match &mut value {
            Value::Map(map) if !map.contains_key("errors") && !map.contains_key("jsonrpc") => {
                map.insert("errors".to_string(), Value::string(errors.join("\n")));
            }
            Value::Map(_) => {}
            _ => tracing::error!(
                "Error found when sending JSON, the JSON is not a map so no errors were added: {}",
                errors.join("; ")
            ),
        }
        error_status()
    };
    if let Some(codes) = codes {
        codes.of_answer(&mut value);
    }
    if value.is_null() {
        send_bytes(status, "application/json", Vec::new());
        return;
    }
    send_bytes(status, "application/json", query_rest::encode_json(&value).into_bytes());
}

/// `ec.web.sendError(errorCode, message, throwable)`, as Java's `WebFacadeImpl.sendError`.
///
/// `text/html` in `Accept` writes the small HTML page, `application/json` or `text/json` writes Java's
/// single-quoted body, and anything else is `text/plain`. An empty message uses the throwable's message,
/// then the name of the code. The path is the request path.
pub(crate) fn send_error(error_code: u16, message: &str, throwable_message: Option<&str>) {
    let name = error_code_name(error_code);
    let message = if !message.is_empty() {
        message.to_string()
    } else if let Some(from_throwable) = throwable_message.filter(|text| !text.is_empty()) {
        from_throwable.to_string()
    } else {
        name.to_string()
    };
    let message = told(message);
    let path = request_path();
    let accept = request_accept();
    let (content_type, body) = if accept.contains("text/html") {
        let mut body = format!(
            "<html><head><meta http-equiv=\"Content-Type\" content=\"text/html;charset=utf-8\"/><title>Error {error_code} {name}</title></head><body>\n<h2>Error {error_code} {name}</h2>\n<p>Problem accessing {}</p>\n",
            crate::screen::sri::encode_html(&path)
        );
        if !message.is_empty() {
            body.push_str(&format!(
                "<p>Reason: {}</p>\n",
                crate::screen::sri::encode_html(&message)
            ));
        }
        body.push_str("</body></html>\n");
        ("text/html;charset=UTF-8", body)
    } else if accept.contains("application/json") || accept.contains("text/json") {
        let body = format!(
            "{{'message':'{}','errorName':'{name}','error':{error_code},'path':'{}'}}",
            json_quote_as_string(&message),
            json_quote_as_string(&path)
        );
        ("application/json;charset=UTF-8", body)
    } else {
        ("text/plain;charset=UTF-8", format!("{error_code} {message} {path}"))
    };
    send_bytes_with_headers(
        error_code,
        vec![("Content-Type".to_string(), content_type.to_string())],
        body.into_bytes(),
    );
}

fn error_code_name(code: u16) -> &'static str {
    match code {
        401 => "Authentication Required",
        403 => "Access Forbidden",
        404 => "Not Found",
        429 => "Too Many Requests",
        500 => "Internal Server Error",
        _ => "",
    }
}

/// Jackson `JsonStringEncoder.quoteAsString`: the escapes inside the quotes, without the quotes.
fn json_quote_as_string(text: &str) -> String {
    let mut out = String::with_capacity(text.len());
    for ch in text.chars() {
        match ch {
            '"' => out.push_str("\\\""),
            '\\' => out.push_str("\\\\"),
            '\u{0008}' => out.push_str("\\b"),
            '\t' => out.push_str("\\t"),
            '\n' => out.push_str("\\n"),
            '\u{000c}' => out.push_str("\\f"),
            '\r' => out.push_str("\\r"),
            ch if (ch as u32) < 0x20 => out.push_str(&format!("\\u{:04x}", ch as u32)),
            ch => out.push(ch),
        }
    }
    out
}

fn request_path() -> String {
    WEB.with(|slot| slot.borrow().as_ref().map(|web| web.path.clone()).unwrap_or_default())
}

fn request_accept() -> String {
    WEB.with(|slot| slot.borrow().as_ref().map(|web| web.accept.clone()).unwrap_or_default())
}

/// `{"errorCode","errors"}` as JSON, with `reasonCodes` as in [`send_json_response`].
pub(crate) fn send_json_error(status: u16, message: &str) {
    send_bytes(status, "application/json", json_error_body(status, message));
}

fn json_error_body(status: u16, message: &str) -> Vec<u8> {
    let mut map = IndexMap::default();
    map.insert("errorCode".to_string(), Value::I64(i64::from(status)));
    map.insert("errors".to_string(), Value::string(message));
    let mut value = Value::Map(map);
    if page_transition() {
        refusal_codes::Codes::default().of_answer(&mut value);
    }
    query_rest::encode_json(&value).into_bytes()
}

/// The type of a plain text answer made here, with its charset (ASVS 4.1.1).
const PLAIN_TEXT: &str = "text/plain;charset=UTF-8";

/// `text/plain` with status 200.
pub(crate) fn send_text_response(text: &str) {
    send_text_response_with(text, None, None);
}

/// `ec.web.sendTextResponse(text, contentType, filename)`, as Java: the text in UTF-8 with the content type (`text/plain`
/// when none is given; `;charset=UTF-8` is added unless it names one), and with a file name an attachment of that name.
pub(crate) fn send_text_response_with(text: &str, content_type: Option<&str>, file_name: Option<&str>) {
    let content_type = content_type
        .map(str::trim)
        .filter(|value| !value.is_empty())
        .unwrap_or("text/plain");
    let content_type = if content_type.to_ascii_lowercase().contains("charset=") {
        content_type.to_string()
    } else {
        format!("{content_type};charset=UTF-8")
    };
    let mut headers = vec![("Content-Type".to_string(), content_type)];
    match file_name.map(str::trim).filter(|value| !value.is_empty()) {
        Some(name) => headers.push(("Content-Disposition".to_string(), attachment_disposition(name))),
        None => headers.push(("Content-Disposition".to_string(), "inline".to_string())),
    }
    // As Java's `sendTextResponseInternal`: with an error in the message facade the errors go instead, with the status
    // of a JSON answer's errors.
    let errors = message_errors();
    if !errors.is_empty() {
        let body: String = errors.iter().map(|error| format!("{error}\n")).collect();
        send_bytes_with_headers(error_status(), headers, told(body).into_bytes());
        return;
    }
    send_bytes_with_headers(200, headers, text.as_bytes().to_vec());
}

/// Java's `WebFacadeImpl.trackingPng`: the 1x1 PNG `/email/{emailMessageId}` returns.
const TRACKING_PNG: [u8; 68] = [
    0x89, 0x50, 0x4E, 0x47, 0x0D, 0x0A, 0x1A, 0x0A, 0x00, 0x00, 0x00, 0x0D, 0x49, 0x48, 0x44, 0x52, 0x00, 0x00, 0x00,
    0x01, 0x00, 0x00, 0x00, 0x01, 0x08, 0x06, 0x00, 0x00, 0x00, 0x1F, 0x15, 0xC4, 0x89, 0x00, 0x00, 0x00, 0x0B, 0x49,
    0x44, 0x41, 0x54, 0x78, 0xDA, 0x63, 0x60, 0x00, 0x02, 0x00, 0x00, 0x05, 0x00, 0x01, 0xE9, 0xFA, 0xDC, 0xD8, 0x00,
    0x00, 0x00, 0x00, 0x49, 0x45, 0x4E, 0x44, 0xAE, 0x42, 0x60, 0x82,
];

/// `ec.web.viewEmailMessage()`: send the tracking PNG, then mark the message viewed. The id in the context
/// (`emailMessageId`, the path parameter) is the capability, so this asks for no login. The image is sent first. A
/// failure of the mark is logged and leaves that image as the response.
pub(crate) fn view_email_message() {
    send_bytes_with_headers(
        200,
        vec![
            ("Content-Type".to_string(), "image/png".to_string()),
            ("Content-Disposition".to_string(), "inline".to_string()),
        ],
        TRACKING_PNG.to_vec(),
    );
    if let Err(err) = mark_email_message_viewed() {
        tracing::error!("Error marking EmailMessage viewed: {err}");
    }
}

/// The label of the key an email's view key is signed with, derived from `webapp-list/webapp[webroot]/session-config@cookie-key`, so its MAC is never a
/// session cookie's.
const EMAIL_VIEW_LABEL: &str = "moqui email view key v1";
/// Bytes of the HMAC kept in a view key: 128 bits, 22 characters of base64url.
const EMAIL_VIEW_TAG_BYTES: usize = 16;

fn email_view_mac(key: &[u8], id: &str) -> Result<hmac::Hmac<sha2::Sha256>, Error> {
    use hmac::{KeyInit as _, Mac as _};
    let mut mac = hmac::Hmac::<sha2::Sha256>::new_from_slice(key)
        .map_err(|_| Error::new("the email view key cannot be used as an HMAC key"))?;
    mac.update(id.as_bytes());
    Ok(mac)
}

/// The view keys: the keyring's `email-view` versions (plans/archive/Sealed-Secrets.md S2), else the key derived from the
/// session cookie key.
fn email_view_keys() -> Result<crate::seal::keyring::SigningKeys, Error> {
    crate::user::purpose_keys(crate::seal::keyring::EMAIL_VIEW, EMAIL_VIEW_LABEL)
        .map_err(|err| Error::new(err.message()))
}

/// The view key of `EmailMessage` `id` for its tracking image, `/email/{key}.png`: `{id}.{tag}`, the tag a keyed MAC of
/// the id, so only the mail that carries it marks the message viewed (plans/archive/Security-Review.md SEC-RTE-01). The mail
/// render puts it in the template context as `emailViewKey`.
///
/// # Errors
///
/// Returns an error when `webapp-list/webapp[webroot]/session-config@cookie-key` is not set or not usable.
pub fn email_view_key(id: &str) -> Result<String, Error> {
    use base64::engine::general_purpose::URL_SAFE_NO_PAD;
    use hmac::Mac as _;
    let tag = email_view_mac(email_view_keys()?.signing_key(), id)?
        .finalize()
        .into_bytes();
    Ok(format!("{id}.{}", URL_SAFE_NO_PAD.encode(&tag[..EMAIL_VIEW_TAG_BYTES])))
}

/// The message id of a view key (`{id}.{tag}`, with any `.png` or other suffix after it) whose tag is right, compared in
/// constant time; None for a bare id or a wrong tag.
fn verified_email_view_id(raw: &str) -> Option<String> {
    use base64::engine::general_purpose::URL_SAFE_NO_PAD;
    use hmac::Mac as _;
    let mut parts = raw.split('.');
    let id = parts.next().filter(|id| !id.is_empty())?;
    let tag = URL_SAFE_NO_PAD.decode(parts.next()?).ok()?;
    if tag.len() != EMAIL_VIEW_TAG_BYTES {
        return None;
    }
    // each version that still verifies: a view key names none, and they are few
    let keys = email_view_keys().ok()?;
    let verified = keys
        .verifying()
        .any(|(_, key)| email_view_mac(key, id).is_ok_and(|mac| mac.verify_truncated_left(&tag).is_ok()));
    verified.then(|| id.to_string())
}

/// Java's `markEmailMessageViewed`, with the view key in place of the bare id (SEC-RTE-01): a missing id returns, and an
/// id without its right tag is a warning and changes nothing. Only a sent message (`ES_SENT`) becomes `ES_VIEWED`, so the
/// image neither takes queued mail out of the Outbox nor rewrites received mail. An unknown id is a warning. The find
/// and the update both run with authorization disabled.
fn mark_email_message_viewed() -> Result<(), Error> {
    let Some(raw) = crate::script::context_value("emailMessageId") else {
        return Ok(());
    };
    let Some(raw) = raw.as_str().filter(|id| !id.is_empty()) else {
        return Ok(());
    };
    let Some(id) = verified_email_view_id(raw) else {
        tracing::warn!("Tried to mark an EmailMessage viewed without a valid view key");
        return Ok(());
    };
    let facade = ExecutionContext::with_current(|ec| ec.factory().entity())
        .flatten()
        .ok_or_else(|| Error::new("no entity facade"))?;
    let found = facade
        .find("moqui.basic.email.EmailMessage")?
        .eq("emailMessageId", Value::string(&id))
        .disable_authz()
        .one()?;
    let Some(message) = found else {
        tracing::warn!("Tried to mark EmailMessage {id} viewed but not found");
        return Ok(());
    };
    if message.get("statusId").and_then(Value::as_str) != Some("ES_SENT") {
        return Ok(());
    }
    let parameters = BTreeMap::from([
        ("emailMessageId".to_string(), Value::string(id)),
        ("statusId".to_string(), Value::string("ES_VIEWED")),
        ("receivedDate".to_string(), crate::user::now_effective_value()),
    ]);
    crate::service::call::sync_checked(
        "update#moqui.basic.email.EmailMessage",
        &parameters,
        &crate::service::call::CallOptions {
            disable_authz: true,
            ..Default::default()
        },
    )?;
    Ok(())
}

/// `attachment; filename="..."; filename*=utf-8''...`: the name with the characters a quoted header value cannot hold
/// replaced, and its percent-encoded UTF-8 form.
fn attachment_disposition(file_name: &str) -> String {
    let safe: String = file_name
        .chars()
        .map(|ch| {
            if ch.is_ascii_graphic() && !matches!(ch, '"' | '\\' | ';') {
                ch
            } else {
                '_'
            }
        })
        .collect();
    let encoded: String = file_name
        .bytes()
        .map(|byte| {
            if byte.is_ascii_alphanumeric() || matches!(byte, b'-' | b'_' | b'.' | b'~') {
                char::from(byte).to_string()
            } else {
                format!("%{byte:02X}")
            }
        })
        .collect();
    format!("attachment; filename=\"{safe}\"; filename*=utf-8''{encoded}")
}

/// `ec.web.sendResourceResponse(location, inline, fileName)`: the file at a resource location (a `#versionName` suffix
/// sends that version, on storage that keeps versions), with the type of its file name, shown inline or as an
/// attachment named `file_name` (the location's last segment when none is given, so a zip or a copy kept under a random
/// name downloads under its own name); a large one streams, and a `Range` or `If-None-Match` of the request is
/// answered. Nothing at the location, a directory, or a version that is not there is 404.
///
/// Only an application's own files (`component://`, `classpath://`) shown inline may be kept by a shared cache, as Java
/// sends every inline resource; anything else (a drive's or a record's file, a temporary zip) is `private, no-store`, so
/// a proxy or a shared browser keeps no copy of what a user was allowed to read; such a file is never sniffed, shown
/// inline it is sandboxed (`file_headers`), and one of an active type is sent as an attachment even when asked inline
/// ([`FileDisposition::Inline`]).
///
/// With `remove_after` a file under `runtime://tmp`, made for this response alone, is removed once it was sent, or when
/// its client went away ([`TemporarySource`]); a file elsewhere stays.
pub(crate) fn send_resource_response(location: &str, inline: bool, file_name: Option<&str>, remove_after: bool) {
    let Some(mut opened) = open_or_answer(location) else {
        return;
    };
    if remove_after {
        match temporary(location) {
            Some(source) => opened.source = std::sync::Arc::new(source),
            None => {
                tracing::warn!("The file at {location} is kept after its response: it is not one under runtime://tmp")
            }
        }
    }
    let base = location.split_once('#').map_or(location, |(base, _)| base);
    let last = base.trim_end_matches('/').rsplit('/').next().unwrap_or(base);
    let file_name = file_name.map(str::trim).filter(|name| !name.is_empty()).unwrap_or(last);
    let application_file = matches!(
        base.split_once("://").map(|(scheme, _)| scheme),
        Some("component" | "classpath")
    );
    // a user's file is shown inline as FileDisposition::Inline shows it: a type that can run script (HTML, SVG, XML,
    // JavaScript) is an attachment, sandboxed or not; only the application's own files are shown whatever their type
    let inline = inline && (application_file || user_file_inline(file_content_type(file_name, last), true).0);
    if let Err(err) = respond_file(&opened, file_name, last, inline, application_file) {
        tracing::warn!(
            "Sending error response, resource at {location} cannot be read: {}",
            err.message()
        );
        send_bytes(
            500,
            PLAIN_TEXT,
            format!("Resource at {location} cannot be read").into_bytes(),
        );
    }
}

/// The file at `location` to remove after it was read, when it is one under `runtime://tmp`.
fn temporary(location: &str) -> Option<TemporarySource> {
    let below = location.strip_prefix("runtime://tmp/")?;
    if below.contains('#') || below.split(['/', '\\']).any(|part| part == "..") {
        return None;
    }
    let found = ExecutionContext::with_current(|ec| ec.factory().resource().get(location)).transpose();
    let path = found.ok()??.file_path()?.to_path_buf();
    TemporarySource::open(path).ok()
}

/// The file at `location` opened for a response, or `None` with the response sent: 404 when nothing is there, 500 when
/// it cannot be read.
fn open_or_answer(location: &str) -> Option<crate::context::Opened> {
    match ExecutionContext::with_current(|ec| ec.factory().resource().open(location)).transpose() {
        Ok(Some(Some(opened))) => Some(opened),
        Ok(_) => {
            tracing::warn!("Sending not found response, resource not found at: {location}");
            send_bytes(
                404,
                PLAIN_TEXT,
                format!("Resource not found at {location}").into_bytes(),
            );
            None
        }
        Err(err) => {
            tracing::warn!(
                "Sending error response, resource at {location} cannot be read: {}",
                err.message()
            );
            send_bytes(
                500,
                PLAIN_TEXT,
                format!("Resource at {location} cannot be read").into_bytes(),
            );
            None
        }
    }
}

/// How [`send_file_response`] sends a file.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum FileDisposition {
    /// A named attachment, saved and never shown.
    Attachment,
    /// Shown in the browser when its type is passive (an image, a PDF, plain text, JSON); a type that can run script
    /// on the application's origin ([`is_active_content_type`]: HTML, SVG, XML, JavaScript) is still an attachment.
    Inline,
    /// Shown even when its type is active: only for content the caller vouches for. It is still sandboxed
    /// (`Content-Security-Policy: sandbox`, so no script runs and it has an origin of its own), but it is shown on the
    /// application's host, so a page a job wrote can, for example, look like one of the application's.
    InlineActive,
}

/// Whether a file of `content_type` shown in a browser can run script or load a page of its own (HTML, XHTML, SVG,
/// XML with its style sheets, JavaScript): such a file sent from the application's origin is an attachment unless
/// the caller opts in ([`FileDisposition`]).
#[must_use]
pub fn is_active_content_type(content_type: &str) -> bool {
    let content_type = content_type
        .split(';')
        .next()
        .unwrap_or(content_type)
        .trim()
        .to_ascii_lowercase();
    matches!(
        content_type.as_str(),
        "text/html"
            | "application/xhtml+xml"
            | "image/svg+xml"
            | "application/xml"
            | "text/xml"
            | "text/xsl"
            | "application/javascript"
            | "text/javascript"
            | "application/ecmascript"
            | "text/ecmascript"
    ) || content_type.ends_with("+xml")
}

/// How a user's file (not the application's own) of `content_type` asked to be shown inline is sent, by every
/// transport (`sendResourceResponse`, a PASS download): (shown inline, sandboxed). A type that can run script
/// ([`is_active_content_type`]) is an attachment, as [`FileDisposition::Inline`] has it; one shown inline is sandboxed,
/// a PDF aside (browsers will not show one in a sandbox, and its viewer has an origin of its own).
#[must_use]
pub fn user_file_inline(content_type: &str, asked_inline: bool) -> (bool, bool) {
    let inline = asked_inline && !is_active_content_type(content_type);
    let base = content_type.split(';').next().unwrap_or_default().trim();
    (inline, inline && !base.eq_ignore_ascii_case("application/pdf"))
}

/// The headers a user's file sent by a transport that sets its own type and caching (the DAV server) adds to them, by
/// the rule of [`user_file_inline`] and [`file_headers`]: never sniffed (`nosniff`), sandboxed
/// (`Content-Security-Policy: sandbox`) unless it is a PDF shown inline, and an attachment named `file_name` when its
/// type can run script, so an HTML or SVG file another user wrote does not run on the application's origin
/// (SEC-FIL-03).
#[must_use]
pub fn user_file_guard_headers(file_name: &str, content_type: &str) -> Vec<(String, String)> {
    let (inline, sandboxed) = user_file_inline(content_type, true);
    let mut headers = vec![("X-Content-Type-Options".to_string(), "nosniff".to_string())];
    if !inline {
        headers.push(("Content-Disposition".to_string(), attachment_disposition(file_name)));
    }
    if sandboxed || !inline {
        headers.push(("Content-Security-Policy".to_string(), "sandbox".to_string()));
    }
    headers
}

/// The policy a user's file is sent with where the application's or a site's pages could load it (SEC-PSF-08): it loads
/// nothing, runs no script and has an origin of its own, as Smithy's raw route answers.
pub const USER_FILE_SANDBOX: &str = "default-src 'none'; sandbox";

/// Whether a file of `content_type` is inert where a page of the same origin could load it: an image, a font, audio or
/// video, a PDF, plain text or CSV, an archive or bytes. Any other type (a script, a style sheet, HTML, XML, JSON) is
/// one an injected `<script src>` or `<link>` could load from the origin (SEC-PSF-08). The same list as mr-pass
/// `Facade.js` and mr-mantle `PassAuthority.js` (`servedType`).
#[must_use]
pub fn is_inert_content_type(content_type: &str) -> bool {
    let base = content_type
        .split(';')
        .next()
        .unwrap_or_default()
        .trim()
        .to_ascii_lowercase();
    let Some((kind, sub)) = base.split_once('/') else {
        return false;
    };
    match kind {
        "image" => matches!(sub, "png" | "jpeg" | "gif" | "webp" | "avif" | "svg+xml"),
        "font" => matches!(sub, "woff" | "woff2" | "ttf" | "otf"),
        "audio" | "video" => {
            !sub.is_empty()
                && sub.bytes().all(|byte| {
                    byte.is_ascii_lowercase() || byte.is_ascii_digit() || matches!(byte, b'.' | b'+' | b'-')
                })
        }
        "application" => matches!(sub, "pdf" | "zip" | "gzip" | "x-gzip" | "x-tar" | "octet-stream"),
        "text" => matches!(sub, "plain" | "csv"),
        _ => false,
    }
}

/// `content_type` when it is inert ([`is_inert_content_type`]), else `application/octet-stream`: the type a user's file
/// is sent with from the application's origin.
#[must_use]
pub fn inert_content_type(content_type: &str) -> &str {
    if is_inert_content_type(content_type) {
        content_type
    } else {
        "application/octet-stream"
    }
}

/// Send `opened` as this request's response, a file named `file_name` as `disposition` says, streamed a window at a
/// time with `Range`, `ETag` and `If-Range` as `sendResourceResponse` sends a resource: for content a service reads
/// from its own storage (a CI artifact's content blob, `send#RunArtifact`) with its own access check, so it is not
/// copied to a file first. Its headers are [`user_download_headers`].
///
/// # Errors
///
/// When the content cannot be read; nothing is sent then, and the caller answers.
pub fn send_file_response(
    opened: &crate::context::Opened,
    file_name: &str,
    disposition: FileDisposition,
) -> Result<(), Error> {
    let headers = user_download_headers(file_name, disposition);
    let conditional = WEB
        .with(|slot| slot.borrow().as_ref().map(|web| web.conditional.clone()))
        .unwrap_or_default();
    crate::screen::static_files::respond_opened(&conditional, headers, opened)
}

/// `resource-facade` `pinned-max-age` when the conf leaves it out or it does not parse: a day.
pub const PINNED_MAX_AGE: u64 = 86_400;

/// How a browser may keep a file sent at a pinned revision ([`send_pinned_response`]): only the user's own browser
/// (`private`, never a shared cache), for `resource-facade` `pinned-max-age` seconds ([`PINNED_MAX_AGE`], a day)
/// without asking again, since the bytes at a revision named in the URL do not change (`immutable`, so a reload does
/// not revalidate either); 0 asks the server each time (`no-cache`). After access is taken away, the ranges that
/// browser already has stay readable there until the max-age passes, and any range it does not have is refused at
/// once.
#[must_use]
pub fn pinned_cache_control() -> String {
    let seconds = crate::resource::setting("pinned-max-age")
        .parse::<u64>()
        .unwrap_or(PINNED_MAX_AGE);
    if seconds == 0 {
        "private, no-cache".to_string()
    } else {
        format!("private, max-age={seconds}, immutable")
    }
}

/// What [`send_pinned_response`] answered.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Pinned {
    /// The pinned content: the bytes or a range of them, a 304, a 416, or a 405 for a method other than GET and HEAD.
    Sent,
    /// 409: the content is not the one pinned (its strong tag is not the checksum, or its size is not the size), so
    /// the caller's record is stale; logged.
    Changed,
}

/// Send `opened`, the content of one fixed revision (a `location#version`), as this request's response, as
/// [`send_file_response`] does with `disposition`, for a reader that asks for it many times by range (a map tile
/// archive, a media file). `checksum` and `size` are what the caller recorded when it pinned the revision: the
/// [`crate::context::ContentAddress`] `tag` and `size` ([`crate::context::ResourceFacade::content_address`]).
///
/// The content must still be that one: when the source has a strong tag (a git object, an LFS object, a content blob,
/// a small `dbresource://` file's digest) it must be `checksum`, and its size must be `size`; otherwise nothing of it is
/// sent and the answer is 409 ([`Pinned::Changed`]). A source with no strong tag (a file on disk) is checked by size
/// only, and the caller guarantees its bytes: a file replaced by one of the same size is not seen. `checksum` is the
/// `ETag` in place of a weak one (a digest of it for a `disk://` file, whose own is its size and time), and the response is kept [`pinned_cache_control`] rather than `no-store`. One
/// `Range` of a GET is answered (206, 416 past the end, the whole file for several ranges), with `If-None-Match`
/// (304) and a strong `If-Range`; HEAD has no body and no range; another method is 405. It writes nothing: the caller
/// checks access on each request first, and records no row per request.
///
/// The URL must name the revision, or a browser keeps the old bytes under it after the content changes.
///
/// # Errors
///
/// When `checksum` cannot be a strong entity tag (empty, weak `W/`, a quote, a space or a control character), and
/// when the content cannot be read; nothing is sent then, and the caller answers.
pub fn send_pinned_response(
    opened: &crate::context::Opened,
    file_name: &str,
    disposition: FileDisposition,
    checksum: &str,
    size: u64,
) -> Result<Pinned, Error> {
    let tag = pinned_tag(checksum)?;
    let conditional = WEB
        .with(|slot| slot.borrow().as_ref().map(|web| web.conditional.clone()))
        .unwrap_or_default();
    if !conditional.is_read() {
        refuse_method();
        return Ok(Pinned::Sent);
    }
    let source = &opened.source;
    let checksum = checksum.trim();
    let holds = source.len() == size && source.tag().is_none_or(|own| own == checksum);
    if !holds {
        tracing::warn!(
            "Refusing a pinned response of {file_name}: pinned as {checksum} of {size} bytes, it is now {} of {} bytes",
            source.tag().unwrap_or_default(),
            source.len()
        );
        send_bytes(
            409,
            PLAIN_TEXT,
            format!("{file_name} changed since it was pinned").into_bytes(),
        );
        return Ok(Pinned::Changed);
    }
    let cache = pinned_cache_control();
    let mut headers = user_download_headers(file_name, disposition);
    for (name, value) in &mut headers {
        if name.eq_ignore_ascii_case("Cache-Control") {
            value.clone_from(&cache);
        }
    }
    crate::screen::static_files::respond_tagged(&conditional, headers, opened, Some(tag))?;
    Ok(Pinned::Sent)
}

/// 405 for a method a file is not read by, with the methods it is.
fn refuse_method() {
    send_bytes(405, PLAIN_TEXT, b"A file is read with GET or HEAD".to_vec());
    add_header("Allow", "GET, HEAD");
}

/// `checksum` as a strong `ETag`, quoted: the characters of an entity tag (RFC 9110 §8.8.3), visible ASCII without
/// `"`, and not weak. One made of a `disk://` file's tag goes out as [`crate::resource::disk::public_tag`].
fn pinned_tag(checksum: &str) -> Result<String, Error> {
    let checksum = checksum.trim();
    let valid = !checksum.is_empty()
        && !checksum.starts_with("W/")
        && checksum.len() <= 256
        && checksum.bytes().all(|byte| byte.is_ascii_graphic() && byte != b'"');
    if !valid {
        return Err(Error::new(
            "a pinned response's checksum must be a strong entity tag: visible ASCII, no quote, not W/",
        ));
    }
    Ok(format!("\"{}\"", crate::resource::disk::public_tag(checksum)?))
}

/// `ec.web.sendPinnedResourceResponse(location, checksum, size, inline, fileName)`: the file at `location#versionName`
/// by [`send_pinned_response`]; whether the pinned content was answered. A method other than GET and HEAD is 405; a
/// checksum that is not a strong tag, or a location without `#versionName` on storage that keeps versions (whose
/// content changes under it), is 500 and logged, before anything is read; nothing there is 404; content that changed
/// is 409.
pub(crate) fn send_pinned_resource_response(
    location: &str,
    checksum: &str,
    size: u64,
    inline: bool,
    file_name: Option<&str>,
) -> bool {
    let method_read = WEB
        .with(|slot| slot.borrow().as_ref().map(|web| web.conditional.is_read()))
        .unwrap_or(true);
    if !method_read {
        refuse_method();
        return false;
    }
    let unversioned = crate::context::split_version(location).is_none()
        && ExecutionContext::with_current(|ec| ec.factory().resource().supports_version(location)).unwrap_or(false);
    let refusal = match pinned_tag(checksum) {
        Err(err) => Some(err.message().to_string()),
        Ok(_) if unversioned => {
            Some("a pinned response needs location#versionName on storage that keeps versions".to_string())
        }
        Ok(_) => None,
    };
    if let Some(refusal) = refusal {
        tracing::error!("Refusing a pinned response of {location}: {refusal}");
        send_bytes(
            500,
            PLAIN_TEXT,
            format!("Resource at {location} cannot be sent pinned").into_bytes(),
        );
        return false;
    }
    let Some(opened) = open_or_answer(location) else {
        return false;
    };
    let base = location.split_once('#').map_or(location, |(base, _)| base);
    let last = base.trim_end_matches('/').rsplit('/').next().unwrap_or(base);
    let file_name = file_name.map(str::trim).filter(|name| !name.is_empty()).unwrap_or(last);
    let disposition = if inline {
        FileDisposition::Inline
    } else {
        FileDisposition::Attachment
    };
    match send_pinned_response(&opened, file_name, disposition, checksum, size) {
        Ok(pinned) => pinned == Pinned::Sent,
        Err(err) => {
            tracing::warn!(
                "Sending error response, resource at {location} cannot be sent: {}",
                err.message()
            );
            send_bytes(
                500,
                PLAIN_TEXT,
                format!("Resource at {location} cannot be sent").into_bytes(),
            );
            false
        }
    }
}

/// The headers of a user's file that a service sends from its own storage ([`send_file_response`]; SEC-PSF-08). Its
/// type is its name's when inert, else `application/octet-stream`, so a file named `x.js` is no script the
/// application's pages could load; it is never sniffed or kept, and has [`USER_FILE_SANDBOX`] (an inline PDF aside,
/// which browsers will not show in a sandbox). [`FileDisposition::InlineActive`] shows a page the caller vouches for
/// (HTML, SVG, XML) by its own type with `sandbox`, as before; a script is never shown.
#[must_use]
pub fn user_download_headers(file_name: &str, disposition: FileDisposition) -> Vec<(String, String)> {
    let named = file_content_type(file_name, file_name);
    let script = named.contains("javascript") || named.contains("ecmascript");
    let vouched_page = disposition == FileDisposition::InlineActive && is_active_content_type(named) && !script;
    let content_type = if vouched_page { named } else { inert_content_type(named) };
    let inline = match disposition {
        FileDisposition::Attachment => false,
        FileDisposition::Inline => is_inert_content_type(named) && !is_active_content_type(named),
        FileDisposition::InlineActive => vouched_page || is_inert_content_type(named),
    };
    let mut headers = vec![
        ("Content-Type".to_string(), content_type.to_string()),
        (
            "Content-Disposition".to_string(),
            if inline {
                "inline".to_string()
            } else {
                attachment_disposition(file_name)
            },
        ),
        ("Cache-Control".to_string(), "private, no-store".to_string()),
        ("X-Content-Type-Options".to_string(), "nosniff".to_string()),
    ];
    if vouched_page {
        headers.push(("Content-Security-Policy".to_string(), "sandbox".to_string()));
    } else if !(inline && content_type == "application/pdf") {
        headers.push(("Content-Security-Policy".to_string(), USER_FILE_SANDBOX.to_string()));
    }
    headers
}

/// The type a file is sent with: by its name, else by the location's last segment, else bytes to save.
fn file_content_type(file_name: &str, last: &str) -> &'static str {
    moqui_lib::resource::content_type_for_name(file_name)
        .or_else(|| moqui_lib::resource::content_type_for_name(last))
        .unwrap_or("application/octet-stream")
}

/// The headers of a file response: its type, how it is shown, and how it may be kept. A user's file (anything not the
/// application's own) is never sniffed as another type (`nosniff`), and one shown inline is sandboxed
/// (`Content-Security-Policy: sandbox`, without `allow-same-origin` or `allow-scripts`): an HTML or SVG file a user
/// or a CI job wrote runs no script and does not have the application's origin, so it cannot act as the signed-in
/// viewer (docs/security/Attack-Surface-Web.md). A PDF is not sandboxed, since browsers will not show one in a sandbox
/// and its viewer has an origin of its own.
fn file_headers(file_name: &str, last: &str, inline: bool, application_file: bool) -> Vec<(String, String)> {
    // a type the name does not tell is bytes to save, never sniffed as a page
    let content_type = file_content_type(file_name, last);
    let mut headers = vec![("Content-Type".to_string(), content_type.to_string())];
    if inline {
        headers.push(("Content-Disposition".to_string(), "inline".to_string()));
    } else {
        headers.push(("Content-Disposition".to_string(), attachment_disposition(file_name)));
    }
    // An inline file of the app gets the conf's `web-resource-inline` headers, as Java's; any other file is the user's.
    if inline && application_file {
        apply_conf_headers(None, "web-resource-inline", &mut headers, false);
    } else {
        headers.push(("Cache-Control".to_string(), "private, no-store".to_string()));
        headers.push(("X-Content-Type-Options".to_string(), "nosniff".to_string()));
        if inline && content_type != "application/pdf" {
            headers.push(("Content-Security-Policy".to_string(), "sandbox".to_string()));
        }
    }
    headers
}

fn respond_file(
    opened: &crate::context::Opened,
    file_name: &str,
    last: &str,
    inline: bool,
    application_file: bool,
) -> Result<(), Error> {
    let headers = file_headers(file_name, last, inline, application_file);
    let conditional = WEB
        .with(|slot| slot.borrow().as_ref().map(|web| web.conditional.clone()))
        .unwrap_or_default();
    crate::screen::static_files::respond_opened(&conditional, headers, opened)
}

/// 302 with a `Location` header. A response that was already sent is left as it is.
pub(crate) fn send_redirect(location: &str) {
    WEB.with(|slot| {
        let mut web = slot.borrow_mut();
        let Some(web) = web.as_mut() else {
            return;
        };
        if web.sent {
            return;
        }
        web.sent = true;
        web.status = 302;
        web.headers.push(("Location".to_string(), location.to_string()));
    });
}

/// 205 with `X-Redirect-To`, the redirect a client router follows for a standalone render.
pub(crate) fn send_reset_content(location: &str) {
    WEB.with(|slot| {
        let mut web = slot.borrow_mut();
        let Some(web) = web.as_mut() else {
            return;
        };
        if web.sent {
            return;
        }
        web.sent = true;
        web.status = 205;
        web.headers.push(("X-Redirect-To".to_string(), location.to_string()));
    });
}

/// A response with its own headers and bytes, such as a static file. One already sent is left alone.
pub fn send_bytes_with_headers(status: u16, headers: Vec<(String, String)>, body: Vec<u8>) {
    WEB.with(|slot| {
        let mut web = slot.borrow_mut();
        let Some(web) = web.as_mut() else {
            return;
        };
        if web.sent {
            return;
        }
        web.sent = true;
        web.status = status;
        web.headers.extend(headers);
        web.body = body;
    });
}

/// A response whose body is `stream`, read by the host as the client takes it. One already sent is left alone.
pub(crate) fn send_stream(status: u16, headers: Vec<(String, String)>, stream: ResponseStream) {
    WEB.with(|slot| {
        let mut web = slot.borrow_mut();
        let Some(web) = web.as_mut() else {
            return;
        };
        if web.sent {
            return;
        }
        web.sent = true;
        web.status = status;
        web.headers.extend(headers);
        web.body.clear();
        web.stream = Some(stream);
    });
}

/// Move the body stream out of the slot, when the response has one.
pub(crate) fn take_stream() -> Option<ResponseStream> {
    WEB.with(|slot| slot.borrow_mut().as_mut().and_then(|web| web.stream.take()))
}

fn send_bytes(status: u16, content_type: &str, body: Vec<u8>) {
    WEB.with(|slot| {
        let mut web = slot.borrow_mut();
        let Some(web) = web.as_mut() else {
            return;
        };
        if web.sent {
            return;
        }
        web.sent = true;
        web.status = status;
        web.headers.push(("Content-Type".to_string(), content_type.to_string()));
        web.body = body;
    });
}

/// The status the response has so far.
pub(crate) fn output_status() -> u16 {
    WEB.with(|slot| slot.borrow().as_ref().map_or(200, |web| web.status))
}

/// Whether a response was already written for this request.
/// The length of the response body so far. None with no web slot.
pub(crate) fn output_body_len() -> Option<usize> {
    WEB.with(|slot| slot.borrow().as_ref().map(|web| web.body.len()))
}

pub(crate) fn output_sent() -> bool {
    WEB.with(|slot| slot.borrow().as_ref().is_some_and(|web| web.sent))
}

/// Forget what was written, so a response can be sent after a body was taken for another use.
pub fn clear_output() {
    WEB.with(|slot| {
        if let Some(web) = slot.borrow_mut().as_mut() {
            // a committed response is the one the client has; no other can be sent instead
            web.sent = web.streaming.as_ref().is_some_and(stream::Streaming::is_committed);
            web.writing = false;
            web.status = 200;
            web.headers.clear();
            web.body.clear();
            web.stream = None;
        }
    });
}

/// What a request had written, set aside while something else uses the slot's output.
pub(crate) struct OutputStash((u16, Vec<(String, String)>, Vec<u8>, bool), Option<ResponseStream>);

/// Take what was written so far and leave the slot empty, for output that is not the response.
pub(crate) fn stash_output() -> OutputStash {
    let stream = take_stream();
    let taken = take_output();
    clear_output();
    OutputStash(taken, stream)
}

/// Put back what [`stash_output`] took, dropping anything written since.
pub(crate) fn restore_output(stash: OutputStash) {
    let (status, headers, body, sent) = stash.0;
    WEB.with(|slot| {
        if let Some(web) = slot.borrow_mut().as_mut() {
            web.status = status;
            web.headers = headers;
            web.body = body;
            web.sent = sent;
            web.stream = stash.1;
        }
    });
}

/// Move the status, headers, body, and sent flag out of the slot.
pub fn take_output() -> (u16, Vec<(String, String)>, Vec<u8>, bool) {
    WEB.with(|slot| {
        slot.borrow_mut()
            .as_mut()
            .map(|web| {
                (
                    web.status,
                    std::mem::take(&mut web.headers),
                    std::mem::take(&mut web.body),
                    web.sent,
                )
            })
            .unwrap_or((200, Vec::new(), Vec::new(), false))
    })
}

/// The status of an answer sent while the message facade holds errors (MD5-5). Errors that are all refusals (a
/// service's or a script's `addError`, the validation errors of the client's input) are 400: the request was refused, and
/// the same request would be refused again, so a client's outbox shows it not sent rather than retrying it (Java answers
/// 500 here, where its REST API answers the same errors 400; SEC-RTE-90 made validation errors 400 first). Any fault (a
/// body that threw, a database error, a timeout: `MessageFacade::add_fault`) is 500, which a client tries again. A
/// sign-in or authorization refusal recorded as an error (a caught error of that kind) is 401 or 403, which a client holds
/// until a sign-in, never a retried 500.
pub(crate) fn error_status() -> u16 {
    ExecutionContext::with_current(|ec| {
        ec.message()
            .class_since(crate::context::ErrorMark::default())
            .map_or(400, crate::context::ErrorClass::status)
    })
    .unwrap_or(500)
}

fn message_errors() -> Vec<String> {
    // Java's `errorsString`: a validation error written with its field, form and service.
    let (mut errors, fields) = ExecutionContext::with_current(|ec| {
        let facade = ec.message();
        (facade.errors_text(), facade.validation_errors().len())
    })
    .unwrap_or_default();
    if page_transition() && fields > 0 {
        let of_fields = errors.split_off(errors.len().saturating_sub(fields));
        errors = errors
            .into_iter()
            .filter_map(|error| refusal_codes::without_lines(error, &of_fields))
            .collect();
        errors.extend(of_fields);
    }
    errors
}

/// Parsed inputs for one request. A JSON list stays beside the parameter map.
pub(crate) struct ParsedBody {
    pub parameters: BTreeMap<String, Value>,
    pub json_list: Option<Vec<Value>>,
    /// Uploaded files by field name: one [`multipart::UploadedFile`] or a list of them, and `_fileUploadList`.
    pub multipart: BTreeMap<String, Value>,
}

/// Body larger than its limit, or a multipart body that cannot be read or holds a program.
pub(crate) enum BodyError {
    TooLarge,
    Multipart(String),
    /// A file part that starts like a program, when the web app does not allow one.
    Executable(String),
}

/// The largest request body: `web-protection` `requests` `max-body` (`webapp-list/webapp[webroot]/web-protection/requests@max-body`, 10 MiB by default), and
/// for a `multipart/form-data` body `max-upload` (`webapp-list/webapp[webroot]/web-protection/requests@max-upload`). The conf of the current context's factory,
/// or the properties with none.
pub fn body_limit(request: &WebRequest) -> usize {
    ExecutionContext::with_current(|ec| body_limit_for(Some(ec.factory().as_ref()), request))
        .unwrap_or_else(|| body_limit_for(None, request))
}

/// [`body_limit`] by the conf of `factory`.
pub fn body_limit_for(factory: Option<&crate::context::ExecutionContextFactory>, request: &WebRequest) -> usize {
    if is_multipart(request) {
        // a servlet that takes smaller uploads says so (`max-upload`), as the PASS API does (SEC-PSA-07)
        if let Some(max) = factory.and_then(|factory| factory.webapp_scripts().max_upload_for(&request.path)) {
            return max;
        }
        parse_size(&protection_setting(factory, "requests", "max-upload")).unwrap_or(DEFAULT_MAX_UPLOAD)
    } else {
        // a servlet that takes larger bodies says so (`max-body`), as a search proxy does for a bulk load
        if let Some(max) = factory.and_then(|factory| factory.webapp_scripts().max_body_for(&request.path)) {
            return max;
        }
        parse_size(&protection_setting(factory, "requests", "max-body")).unwrap_or(DEFAULT_MAX_BODY)
    }
}

/// The cap on a body sent with no user (no session signed in, no key, no Basic credentials that hold): `max-body`,
/// when that is below the request's [`body_limit_for`] (a `multipart/form-data` body's `max-upload`, or the larger
/// `max-body` of a servlet such as the search proxies), but for an upload to a path that takes uploads without a user
/// (`web-protection` `requests` `anonymous-upload-paths`: path prefixes, comma separated, such as a public share's file
/// drop). None when no such cap applies. The host asks who sent the request only when the body may be larger, so an
/// anonymous request cannot have the server spool up to `max-upload` (SEC-RTE-07), or hold a servlet's larger body in
/// memory (SEC-RTE-84), before anything is checked.
pub fn anonymous_upload_limit(
    factory: Option<&crate::context::ExecutionContextFactory>,
    request: &WebRequest,
) -> Option<usize> {
    let anonymous = parse_size(&protection_setting(factory, "requests", "max-body")).unwrap_or(DEFAULT_MAX_BODY);
    if body_limit_for(factory, request) <= anonymous {
        return None;
    }
    if !is_multipart(request) {
        return Some(anonymous);
    }
    let paths = protection_setting(factory, "requests", "anonymous-upload-paths");
    (!open_upload_path(&paths, &request.path)).then_some(anonymous)
}

/// Whether `path` is under one of `paths` (prefixes, comma separated) and does not climb out of it: a `..` segment,
/// also percent-encoded, could start with an open prefix and reach another screen.
fn open_upload_path(paths: &str, path: &str) -> bool {
    let climbs = path.split('/').any(|part| part == "..") || path.to_ascii_lowercase().contains("%2e");
    !climbs
        && paths
            .split(',')
            .map(str::trim)
            .filter(|prefix| !prefix.is_empty())
            .any(|prefix| path.starts_with(prefix))
}

/// The `webroot` webapp's `web-protection` setting: the attribute `name` of its child `child` (empty for
/// `web-protection` itself), of `factory`'s conf, else the running conf ([`conf_env::setting`]).
pub fn protection_setting(
    factory: Option<&crate::context::ExecutionContextFactory>,
    child: &str,
    name: &str,
) -> String {
    match factory {
        Some(factory) => factory.web_protection_setting("webroot", child, name),
        None if child.is_empty() => conf_env::setting(&format!("{}/web-protection@{name}", conf_env::WEBROOT)),
        None => conf_env::setting(&format!("{}/web-protection/{child}@{name}", conf_env::WEBROOT)),
    }
}

pub fn is_multipart(request: &WebRequest) -> bool {
    request
        .header("content-type")
        .unwrap_or("")
        .trim_start()
        .get(..10)
        .is_some_and(|start| start.eq_ignore_ascii_case("multipart/"))
}

/// Whether the current request's parameters are a form's or a link's, whose number text is the user's. A JSON body has
/// what a program wrote. False with no request.
pub(crate) fn sent_by_form() -> bool {
    current_request().is_some_and(|request| {
        let media = request
            .header("content-type")
            .unwrap_or("")
            .split(';')
            .next()
            .unwrap_or("")
            .trim();
        media.is_empty() || media.eq_ignore_ascii_case("application/x-www-form-urlencoded") || is_multipart(&request)
    })
}

const DEFAULT_MAX_UPLOAD: usize = 2 * 1024 * 1024 * 1024;

/// The `webroot` webapp's `web-protection` `requests` `max-upload`: bytes, or a number with a `k`, `m` or `g` suffix.
/// 2 GiB when unset or not a size.
pub fn max_upload() -> usize {
    parse_size(&protection_setting(None, "requests", "max-upload")).unwrap_or(DEFAULT_MAX_UPLOAD)
}

/// Bytes, or a number with a `k`, `m` or `g` suffix. `None` when `text` is not a size.
pub fn parse_size(text: &str) -> Option<usize> {
    let text = text.trim().to_ascii_lowercase();
    let (digits, unit) = if let Some(digits) = text.strip_suffix('k') {
        (digits, 1024)
    } else if let Some(digits) = text.strip_suffix('m') {
        (digits, 1024 * 1024)
    } else if let Some(digits) = text.strip_suffix('g') {
        (digits, 1024 * 1024 * 1024)
    } else {
        (text.as_str(), 1)
    };
    digits
        .trim()
        .parse::<usize>()
        .ok()
        .and_then(|number| number.checked_mul(unit))
        .filter(|size| *size > 0)
}

fn upload_executable_allowed() -> bool {
    webroot_setting(None, "upload-executable-allow") == "true"
}

/// The `webroot` webapp's attribute `name` (Java's `WebappInfo`): of `factory`'s conf, else the running conf
/// ([`conf_env::webroot_setting`]).
fn webroot_setting(factory: Option<&crate::context::ExecutionContextFactory>, name: &str) -> String {
    match factory {
        Some(factory) => factory.webapp_setting("webroot", name),
        None => conf_env::webroot_setting(name),
    }
}

/// Query, then a form body. A JSON object fills a name only when those did not already set it.
/// A multipart text field is not added onto a name the query already has. A JSON list is not merged
/// into the map. A repeated name inside the query, or inside the form body, stays a list.
pub(crate) fn parse_body(request: &WebRequest) -> Result<ParsedBody, BodyError> {
    if request.body.len() > body_limit(request) {
        return Err(BodyError::TooLarge);
    }
    let content_type = request.header("content-type").unwrap_or("").to_ascii_lowercase();
    let media = content_type.split(';').next().unwrap_or("").trim();
    let mut pairs = request.query.clone();
    let mut json_list = None;
    let mut multipart_files = BTreeMap::new();
    if media.starts_with("multipart/") {
        let parsed = match &request.multipart {
            Some(parsed) => multipart::Parsed::clone(parsed),
            None => multipart::parse(request.header("content-type").unwrap_or(""), &request.body)
                .map_err(|err| BodyError::Multipart(err.to_string()))?,
        };
        // The query wins. A multipart text field of a name the query already set is left out,
        // so the parameter stays the query value and does not become a list of both.
        let query_names: HashSet<&str> = request.query.iter().map(|(name, _)| name.as_str()).collect();
        for (name, value) in parsed.fields {
            if !query_names.contains(name.as_str()) {
                pairs.push((name, value));
            }
        }
        if !upload_executable_allowed() {
            if let Some(file) = parsed.files.iter().find(|file| file.is_executable()) {
                return Err(BodyError::Executable(file.file_name.clone()));
            }
        }
        let mut grouped: BTreeMap<String, Vec<Value>> = BTreeMap::new();
        let mut all = Vec::new();
        for file in parsed.files {
            let name = file.field_name.clone();
            let value = file.into_value();
            if !multipart::is_piece(&name, &request.path) {
                all.push(value.clone());
            }
            grouped.entry(name).or_default().push(value);
        }
        for (name, mut values) in grouped {
            multipart_files.insert(
                name,
                if values.len() == 1 {
                    values.remove(0)
                } else {
                    Value::List(values)
                },
            );
        }
        multipart_files.insert("_fileUploadList".to_string(), Value::List(all));
        return Ok(ParsedBody {
            parameters: pairs_to_parameters(pairs),
            json_list,
            multipart: multipart_files,
        });
    }
    if request.body.is_empty() {
        return Ok(ParsedBody {
            parameters: pairs_to_parameters(pairs),
            json_list,
            multipart: multipart_files,
        });
    }
    // Only a form type is a form, as the servlet parses one; a body with no type is no parameter at all.
    if media == "application/x-www-form-urlencoded" {
        pairs.extend(form_pairs(&String::from_utf8_lossy(&request.body)));
        return Ok(ParsedBody {
            parameters: pairs_to_parameters(pairs),
            json_list,
            multipart: multipart_files,
        });
    }
    let mut parameters = pairs_to_parameters(pairs);
    // As Java's WebFacadeImpl: a body of a text type (`ResourceReference.isTextContentType`) that is not a form is
    // `_requestBodyText`, and a JSON one is read as well. An object's fields are parameters, an array is
    // `_requestBodyJsonList`, and JSON that does not parse is `_requestBodyJsonParseError` for the screen or service to
    // answer, not a refused request. A binary body is no parameter.
    if !moqui_lib::resource::is_text_content_type(media) {
        return Ok(ParsedBody {
            parameters,
            json_list,
            multipart: multipart_files,
        });
    }
    let text = String::from_utf8_lossy(&request.body).into_owned();
    parameters.insert("_requestBodyText".to_string(), Value::String(text.clone()));
    if media == "application/json" || media == "text/json" || media.ends_with("+json") {
        match crate::service::parse_json(&text) {
            Ok(Value::Map(map)) => {
                for (key, value) in map {
                    // A name the query already set stays. This body is JSON, not a form.
                    parameters.entry(key).or_insert(value);
                }
            }
            Ok(Value::List(items)) => {
                // The REST batch form takes a list of objects.
                if items.iter().all(|item| matches!(item, Value::Map(_))) {
                    json_list = Some(items.clone());
                }
                parameters.insert("_requestBodyJsonList".to_string(), Value::List(items));
            }
            Ok(_) => {}
            Err(err) => {
                tracing::warn!("Error parsing HTTP request body JSON: {}", err.message());
                parameters.insert("_requestBodyJsonParseError".to_string(), Value::string(err.message()));
            }
        }
    }
    Ok(ParsedBody {
        parameters,
        json_list,
        multipart: multipart_files,
    })
}

/// One value stays a string. A name that repeats becomes a list in request order.
/// A lone non-breaking space is Java's "no parameter" value (`WebUtilities.simplifyRequestParameters`): the html
/// remote options post it for an empty option, and the name is null, which still hides a JSON or saved value.
const NO_PARAMETER: &str = "\u{a0}";

fn pairs_to_parameters(pairs: Vec<(String, String)>) -> BTreeMap<String, Value> {
    let mut grouped: BTreeMap<String, Vec<String>> = BTreeMap::new();
    for (key, value) in pairs {
        grouped.entry(key).or_default().push(value);
    }
    grouped
        .into_iter()
        .map(|(key, values)| {
            let value = match <[String; 1]>::try_from(values) {
                Ok([only]) if only == NO_PARAMETER => Value::Null,
                Ok([only]) => Value::string(only),
                Err(values) => Value::List(values.into_iter().map(Value::string).collect()),
            };
            (key, value)
        })
        .collect()
}

/// Multipart files fill names the query and the form body did not already set.
pub(crate) fn overlay_multipart(parameters: &mut BTreeMap<String, Value>, files: &BTreeMap<String, Value>) {
    for (name, value) in files {
        parameters.entry(name.clone()).or_insert_with(|| value.clone());
    }
}

/// Split `a=1&b=2` into decoded pairs.
pub fn form_pairs(text: &str) -> Vec<(String, String)> {
    let mut pairs = Vec::new();
    for part in text.split('&') {
        if part.is_empty() {
            continue;
        }
        let (key, value) = part.split_once('=').unwrap_or((part, ""));
        pairs.push((percent_decode(key), percent_decode(value)));
    }
    pairs
}

/// Decode `+` and `%XX`. A malformed escape is kept as written.
pub fn percent_decode(text: &str) -> String {
    String::from_utf8_lossy(&decode_bytes(text, true)).into_owned()
}

/// Decode `%XX` in a name of a URL path, as a servlet decodes its path: a `+` is itself, and a malformed escape is kept
/// as written. A name whose bytes do not decode to UTF-8 is kept as written.
pub fn percent_decode_path(text: &str) -> String {
    if !text.contains('%') {
        return text.to_string();
    }
    String::from_utf8(decode_bytes(text, false)).unwrap_or_else(|_| text.to_string())
}

/// The bytes of `text` with `%XX` decoded, and `+` as a space when `plus` (a form value).
fn decode_bytes(text: &str, plus: bool) -> Vec<u8> {
    let bytes = text.as_bytes();
    let mut out = Vec::with_capacity(bytes.len());
    let mut index = 0;
    while index < bytes.len() {
        match bytes[index] {
            b'+' if plus => {
                out.push(b' ');
                index += 1;
            }
            b'%' => match bytes.get(index + 1..index + 3) {
                Some(&[high, low]) if let Some(byte) = hex_pair(high, low) => {
                    out.push(byte);
                    index += 3;
                }
                _ => {
                    out.push(b'%');
                    index += 1;
                }
            },
            byte => {
                out.push(byte);
                index += 1;
            }
        }
    }
    out
}

fn hex_pair(high: u8, low: u8) -> Option<u8> {
    let high = char::from(high).to_digit(16)?;
    let low = char::from(low).to_digit(16)?;
    u8::try_from(high * 16 + low).ok()
}

/// `Authorization: Basic` user and password. The split is the first colon.
pub fn basic_credentials(header: &str) -> Option<(String, String)> {
    let rest = header.trim();
    let rest = rest
        .strip_prefix("Basic ")
        .or_else(|| rest.strip_prefix("basic "))
        .or_else(|| rest.strip_prefix("BASIC "))?;
    let bytes = STANDARD.decode(rest.trim()).ok()?;
    let text = String::from_utf8(bytes).ok()?;
    let (user, password) = text.split_once(':')?;
    Some((user.to_string(), password.to_string()))
}

/// Cookie value for `name` from a `Cookie` header.
pub fn cookie_value(header: &str, name: &str) -> Option<String> {
    for part in header.split(';') {
        let Some((key, value)) = part.trim().split_once('=') else {
            continue;
        };
        if key.trim() == name {
            return Some(value.trim().to_string());
        }
    }
    None
}

/// The session cookie of a request, by the name of its scheme ([`crate::user::session_cookie_name`]): over https only
/// `__Host-moqui.session`, so a plain `moqui.session` another host of the domain set is no session there (SEC-WEB-05).
pub(crate) fn session_cookie_of(request: &WebRequest) -> Option<String> {
    if let Some(value) = request.session_cookie.as_ref().filter(|text| !text.is_empty()) {
        return Some(value.clone());
    }
    request
        .header("cookie")
        .and_then(|header| cookie_value(header, &crate::user::session_cookie_name(request.https)))
}

pub(crate) fn visitor_cookie_of(request: &WebRequest) -> Option<String> {
    if let Some(value) = request.visitor_cookie.as_ref().filter(|text| !text.is_empty()) {
        return Some(value.clone());
    }
    let header = request.header("cookie")?;
    cookie_value(header, crate::user::visitor_cookie_name(request.https)).filter(|value| !value.is_empty())
}

/// The client's address: what the proxy in front names in `client-ip-header`, when that proxy is believed
/// ([`address::ClientAddressing`]), else the socket peer.
pub fn client_ip(request: &WebRequest) -> String {
    let addressing = client_addressing();
    if addressing.header().is_empty() {
        return request.peer_ip.clone();
    }
    let Ok(peer) = request.peer_ip.trim().parse::<std::net::IpAddr>() else {
        return request.peer_ip.clone();
    };
    let client = addressing.resolve(peer, request.header(addressing.header()));
    if client == peer.to_canonical() {
        request.peer_ip.clone()
    } else {
        client.to_string()
    }
}

/// The current factory's [`address::ClientAddressing`], read once; from the properties with no current context.
pub fn client_addressing() -> std::sync::Arc<address::ClientAddressing> {
    ExecutionContext::with_current(|ec| ec.factory().extension(address::ClientAddressing::of_factory))
        .unwrap_or_else(|| std::sync::Arc::new(address::ClientAddressing::of_properties()))
}

/// `WebUtilities.ipMatches`: comma separated patterns, each four dot separated parts of a number,
/// `*`, or a `low-high` range; an IPv6 pattern must equal the address.
pub(crate) fn ip_matches(patterns: &str, address: &str) -> bool {
    let canon = canonical_ip(address);
    if canon.is_empty() {
        return false;
    }
    patterns.split(',').map(str::trim).filter(|raw| !raw.is_empty()).any(|raw| {
        if raw == "*" || raw == "*.*.*.*" {
            return true;
        }
        let pattern = canonical_ip(raw);
        if pattern.contains(':') || canon.contains(':') {
            return pattern.eq_ignore_ascii_case(&canon);
        }
        let (pattern_parts, address_parts): (Vec<&str>, Vec<&str>) = (pattern.split('.').collect(), canon.split('.').collect());
        pattern_parts.len() == 4
            && address_parts.len() == 4
            && pattern_parts.iter().zip(&address_parts).all(|(part, value)| {
                let Ok(number) = value.parse::<u32>() else {
                    return false;
                };
                if *part == "*" {
                    return true;
                }
                match part.split_once('-') {
                    Some((low, high)) => matches!((low.parse::<u32>(), high.parse::<u32>()), (Ok(low), Ok(high)) if number >= low && number <= high),
                    None => part.parse::<u32>().is_ok_and(|expected| expected == number),
                }
            })
    })
}

fn canonical_ip(text: &str) -> String {
    let mut text = text.trim().trim_start_matches('[').trim_end_matches(']').to_string();
    if let Some(at) = text.find('%') {
        text.truncate(at);
    }
    if let Some(rest) = text.to_ascii_lowercase().strip_prefix("::ffff:") {
        if rest.contains('.') {
            return rest.to_string();
        }
    }
    text
}

pub(crate) fn require_session_token() -> bool {
    webroot_setting(None, "require-session-token") != "false"
}

fn handle_cors(factory: Option<&crate::context::ExecutionContextFactory>) -> bool {
    webroot_setting(factory, "handle-cors") != "false"
}

fn allow_origins(factory: Option<&crate::context::ExecutionContextFactory>) -> Vec<String> {
    webroot_setting(factory, "allow-origins")
        .split(',')
        .map(str::trim)
        .filter(|text| !text.is_empty())
        .map(str::to_string)
        .collect()
}

/// The `Origin` of a request CORS refuses, as `MoquiServlet.handleCors`: CORS is on, the request names an origin and
/// [`origin::origin_allowed_by`] does not allow it. The caller answers 401 before the request runs.
///
/// The request's own origin is its scheme, host and port ([`origin::request_own_origins`]), also behind a proxy that
/// rewrites `Host`: the `X-Forwarded-Host` and `X-Forwarded-Port` of a proxy whose forwarding headers are believed, as
/// Jetty's `ForwardedRequestCustomizer` made them Java's server name and port, or the conf webapp's URLs. Java compares
/// the host only.
///
/// An [`opaque_no_cors_read`] goes on whatever the origin, with no CORS headers.
pub(crate) fn refused_origin<'a>(
    factory: &crate::context::ExecutionContextFactory,
    request: &'a WebRequest,
) -> Option<&'a str> {
    if !handle_cors(Some(factory)) || opaque_no_cors_read(request) {
        return None;
    }
    let origin = request.header("origin").filter(|origin| !origin.trim().is_empty())?;
    let own = origin::request_own_origins(factory, request);
    (!origin::origin_allowed_by(Some(factory), Some(origin), &own)).then_some(origin)
}

/// A `<script>`, style sheet, font or image load (`GET` or `HEAD`, `Sec-Fetch-Mode: no-cors`) by a document of an opaque
/// origin, which some Chromium builds send with `Origin: null` (Debian 13's Chromium 156 does, Chrome 158 sends no
/// `Origin`). Its answer reaches the requester only as an opaque response, as any other site's `<script src>` gets it,
/// so the origin decides nothing; refusing it kept the Assist canvas frame (`/assist/sandbox` in
/// `<iframe sandbox="allow-scripts">`) from loading Vue and its runtime. A `cors` fetch or a `POST` from `null` stays
/// refused.
fn opaque_no_cors_read(request: &WebRequest) -> bool {
    (request.method.eq_ignore_ascii_case("get") || request.method.eq_ignore_ascii_case("head"))
        && request
            .header("origin")
            .is_some_and(|origin| origin.trim().eq_ignore_ascii_case("null"))
        && request
            .header("sec-fetch-mode")
            .is_some_and(|mode| mode.trim().eq_ignore_ascii_case("no-cors"))
}

/// The conf's `screen-render` headers on every response, as the baseline under what the response set itself (a vault
/// screen's request gets the vault screens' policy built on it: [`vault_policy`]), and `screen-secure` on https; then
/// CORS when the origin is allowed.
pub fn finish_response(
    factory: &crate::context::ExecutionContextFactory,
    request: &WebRequest,
    mut response: WebResponse,
    preflight: bool,
) -> WebResponse {
    let own_policy = has_header(&response.headers, "content-security-policy");
    let own_opener = has_header(&response.headers, OPENER_POLICY);
    apply_conf_headers(Some(factory), "screen-render", &mut response.headers, true);
    if !own_opener && (sign_in_path(&request.path) || sandboxed(&response.headers)) {
        response
            .headers
            .retain(|(name, _)| !name.eq_ignore_ascii_case(OPENER_POLICY));
    }
    vault_policy::apply(
        factory,
        request.header("host").unwrap_or(""),
        &request.path,
        own_policy,
        &mut response.headers,
    );
    append_csp(&mut response.headers, &factory.webapp_setting("webroot", "csp-append"));
    // What a signed-in user is answered loads in no other site's page. Not a static file, whatever its caching: the frame
    // of an Assist canvas has an origin of its own and loads Vue from here, in the apps with the user's key on the
    // request. Nor an answer that says a shared cache may keep it (a shop's image), which hands its headers to anyone.
    if response.http_log.user_id.is_some() && !response.static_file && !is_public(&response) {
        apply_signed_in_headers(factory, &mut response.headers);
    }
    if own_policy {
        frame_ancestors_of_own_policy(&mut response.headers);
    }
    // HSTS holds for every port of a host (RFC 6797), so on localhost a trusted dev certificate would send the plain
    // dev listener and any other local server to https for a year.
    if request.https && !is_localhost(request.header("host").unwrap_or("")) {
        apply_conf_headers(Some(factory), "screen-secure", &mut response.headers, true);
    }
    // the same decision as refused_origin, so an origin that got through gets its CORS headers
    if let Some(origin) = request.header("origin").filter(|text| !text.trim().is_empty()) {
        if handle_cors(Some(factory)) && !opaque_no_cors_read(request) && refused_origin(factory, request).is_none() {
            apply_cors(factory, request, &mut response.headers, origin, preflight);
        }
    }
    response
}

const OPENER_POLICY: &str = "Cross-Origin-Opener-Policy";

/// The conf's `screen-signed-in` headers on what a signed-in user is answered, but those the answer has.
pub fn apply_signed_in_headers(factory: &crate::context::ExecutionContextFactory, headers: &mut Vec<(String, String)>) {
    apply_conf_headers(Some(factory), "screen-signed-in", headers, true);
}

/// Whether the response says a shared cache may keep it: a `Cache-Control` with the `public` directive.
pub(crate) fn is_public(response: &WebResponse) -> bool {
    response
        .headers
        .iter()
        .filter(|(name, _)| name.eq_ignore_ascii_case("cache-control"))
        .flat_map(|(_, value)| value.split(','))
        .any(|directive| directive.trim().eq_ignore_ascii_case("public"))
}

fn has_header(headers: &[(String, String)], name: &str) -> bool {
    headers.iter().any(|(key, _)| key.eq_ignore_ascii_case(name))
}

/// Whether `path` is a step of signing in: the sign-in page, single sign-on, or this server's OAuth consent. A program on
/// another site that opens the consent in a pop-up (an MCP client) is told of it by `window.opener` when the pop-up comes
/// back to its page, which a `Cross-Origin-Opener-Policy` anywhere on the way cuts, so these have none; every page after
/// the sign-in has it, and an opener loses its hold on the window there.
fn sign_in_path(path: &str) -> bool {
    matches!(path.split('/').nth(1), Some("Login" | "sso" | "oauth"))
}

/// Whether a policy of `headers` sandboxes the answer. A browser refuses a page that is both sandboxed and has a
/// `Cross-Origin-Opener-Policy`, so a user's file opened in a tab gets no such policy; its origin is its own anyway.
fn sandboxed(headers: &[(String, String)]) -> bool {
    headers
        .iter()
        .filter(|(name, _)| name.eq_ignore_ascii_case("content-security-policy"))
        .flat_map(|(_, value)| value.split([';', ',']))
        .filter_map(|directive| directive.split_whitespace().next())
        .any(|name| name.eq_ignore_ascii_case("sandbox"))
}

/// The security headers of the conf an answer made outside the screen chain lacks (a route of the host, a refusal before
/// the router; [`finish_response`] has seen to a screen's): the `screen-render` headers but `Cache-Control`, which says
/// how an answer may be kept, and `screen-secure` when `https` to a `host` not under `localhost`, each only where
/// `present` has none. An answer's own policy is given `frame-ancestors` where it has none, and `webapp@csp-append`'s
/// directives (where violations are reported), as the second value: that policy, to put in place of the answer's. A 304 gets no policy, since a browser puts a 304's headers in place of those it kept,
/// and a file's sandbox would be lost.
#[must_use]
pub fn missing_security_headers(
    factory: &crate::context::ExecutionContextFactory,
    https: bool,
    host: &str,
    path: &str,
    status: u16,
    present: Vec<(String, String)>,
) -> (Vec<(String, String)>, Option<String>) {
    let is_policy = |name: &str| name.eq_ignore_ascii_case("content-security-policy");
    let had = present.len();
    let own_policy = has_header(&present, "content-security-policy");
    let mut headers = present;
    let no_opener_policy = sign_in_path(path) || sandboxed(&headers);
    apply_conf_headers(Some(factory), "screen-render", &mut headers, true);
    if https && !is_localhost(host) {
        apply_conf_headers(Some(factory), "screen-secure", &mut headers, true);
    }
    let append = factory.webapp_setting("webroot", "csp-append");
    let policy = if own_policy && status != 304 {
        // several policies of one answer are one header, with a comma
        let policies = |headers: &[(String, String)]| -> Vec<String> {
            let found = headers.iter().filter(|(name, _)| is_policy(name));
            found.map(|(_, value)| value.clone()).collect()
        };
        let own = policies(&headers);
        append_csp(&mut headers, &append);
        frame_ancestors_of_own_policy(&mut headers);
        Some(policies(&headers))
            .filter(|now| *now != own)
            .map(|now| now.join(", "))
    } else {
        None
    };
    let mut added = headers.split_off(had);
    added.retain(|(name, _)| {
        !(name.eq_ignore_ascii_case("cache-control")
            || (status == 304 && is_policy(name))
            || (no_opener_policy && name.eq_ignore_ascii_case(OPENER_POLICY)))
    });
    if !own_policy && status != 304 {
        append_csp(&mut added, &append);
    }
    (added, policy)
}

/// An answer's own policy that says nothing of frames (a user's file in its sandbox, an application's print page) gets
/// `frame-ancestors 'self'`: the word of the `X-Frame-Options: sameorigin` sent with it, for the browsers that go by the
/// policy. Only the first policy header.
fn frame_ancestors_of_own_policy(headers: &mut [(String, String)]) {
    let policies = || {
        headers
            .iter()
            .filter(|(name, _)| name.eq_ignore_ascii_case("content-security-policy"))
    };
    if policies().any(|(_, value)| value.to_ascii_lowercase().contains("frame-ancestors")) {
        return;
    }
    let Some((_, value)) = headers
        .iter_mut()
        .find(|(name, _)| name.eq_ignore_ascii_case("content-security-policy"))
    else {
        return;
    };
    let kept = value.trim().trim_end_matches(';').trim_end();
    *value = if kept.is_empty() {
        "frame-ancestors 'self'".to_string()
    } else {
        format!("{kept}; frame-ancestors 'self'")
    };
}

/// `webapp@csp-append`'s directives added to the response's `Content-Security-Policy` (each policy, with a semicolon),
/// or set as its policy where it has none: the Desktop app's sidecar adds `upgrade-insecure-requests`, so a page's
/// `http://` loads of other hosts go over https as they do in the app's own windows (plans/archive/Security-Review.md
/// SEC-CLI-105). Nothing for an empty `append`.
pub(crate) fn append_csp(headers: &mut Vec<(String, String)>, append: &str) {
    let append = append.trim().trim_matches(';').trim();
    if append.is_empty() {
        return;
    }
    let mut found = false;
    for (name, value) in headers.iter_mut() {
        if name.eq_ignore_ascii_case("content-security-policy") {
            found = true;
            if !value.contains(append) {
                let kept = value.trim().trim_end_matches(';').trim_end().to_string();
                *value = if kept.is_empty() {
                    append.to_string()
                } else {
                    format!("{kept}; {append}")
                };
            }
        }
    }
    if !found {
        headers.push(("Content-Security-Policy".to_string(), append.to_string()));
    }
}

/// Java's `WebappInfo.addHeaders`: the conf's `response-header` entries for `kind` (`screen-render`, `cors-actual`). An
/// entry replaces the header, or adds a value when it says `add="true"`. With `only_missing`, a header the response
/// already has is left as it is. With no factory given, the current context's conf, else the shipped entries.
///
/// A response that sets its own `Content-Security-Policy` with `frame-ancestors` gets no `X-Frame-Options`: the policy
/// says who may frame it (a theme preview framed by its editor's origin, impl-commerce P5), and a browser that knows
/// `frame-ancestors` ignores `X-Frame-Options` anyway, while an older one would refuse the allowed parent.
pub(crate) fn apply_conf_headers(
    factory: Option<&crate::context::ExecutionContextFactory>,
    kind: &str,
    headers: &mut Vec<(String, String)>,
    only_missing: bool,
) {
    let entries = match factory {
        Some(factory) => factory.response_headers("webroot", kind),
        None => ExecutionContext::with_current(|ec| ec.factory().response_headers("webroot", kind))
            .unwrap_or_else(|| crate::context::ExecutionContextFactory::default_response_headers(kind)),
    };
    let own_frame_ancestors = headers.iter().any(|(key, value)| {
        key.eq_ignore_ascii_case("content-security-policy") && value.to_ascii_lowercase().contains("frame-ancestors")
    });
    for (name, value, add) in entries {
        if only_missing && headers.iter().any(|(key, _)| key.eq_ignore_ascii_case(&name)) {
            continue;
        }
        if own_frame_ancestors && name.eq_ignore_ascii_case("x-frame-options") {
            continue;
        }
        if !add {
            headers.retain(|(key, _)| !key.eq_ignore_ascii_case(&name));
        }
        headers.push((name, value));
    }
}

/// The conf's first `response-header` value of `name` for `kind`, such as a `Cache-Control`.
pub(crate) fn conf_header(kind: &str, name: &str) -> Option<String> {
    let mut headers = Vec::new();
    apply_conf_headers(None, kind, &mut headers, false);
    headers
        .into_iter()
        .find(|(key, _)| key.eq_ignore_ascii_case(name))
        .map(|(_, value)| value)
}

/// `localhost` or a name under it, with or without a port.
fn is_localhost(host: &str) -> bool {
    let host = host_without_port(host).to_ascii_lowercase();
    host == "localhost" || host.ends_with(".localhost")
}

/// The webapp `http-host`, empty when no context is entered or the property is empty. An absolute
/// `returnTo` is then refused, which is the default conf.
fn configured_webapp_host() -> String {
    ExecutionContext::with_current(|ec| ec.factory().webapp_setting("webroot", "http-host")).unwrap_or_default()
}

/// `example.com:8080` is `example.com`, and `[::1]:8080` is `[::1]`.
pub(crate) fn host_without_port(host: &str) -> &str {
    if host.starts_with('[') {
        return host.split_inclusive(']').next().unwrap_or(host);
    }
    host.split(':').next().unwrap_or(host)
}

/// The allowed origin, then the conf's `cors-preflight` or `cors-actual` headers, as `MoquiServlet.handleCors`.
/// The CORS headers for an allowed `origin`. An origin that only `*` allows gets no `Access-Control-Allow-Credentials`,
/// so a browser sends it no cookie and lets it read no signed-in answer; the request's own origin and the ones
/// `allow-origins` names keep it (SEC-WEB-10).
fn apply_cors(
    factory: &crate::context::ExecutionContextFactory,
    request: &WebRequest,
    headers: &mut Vec<(String, String)>,
    origin: &str,
    preflight: bool,
) {
    headers.push(("Access-Control-Allow-Origin".to_string(), origin.to_string()));
    let kind = if preflight { "cors-preflight" } else { "cors-actual" };
    apply_conf_headers(Some(factory), kind, headers, false);
    let own = origin::request_own_origins(factory, request);
    if !origin::origin_credentialed_by(Some(factory), Some(origin), &own) {
        headers.retain(|(name, _)| !name.eq_ignore_ascii_case("access-control-allow-credentials"));
    }
}

/// Names a response never carries: `WebUtilities.stripCredentialParameters`, compared without case.
pub const CREDENTIAL_PARAMETER_NAMES: [&str; 13] = [
    "password",
    "oldpassword",
    "newpassword",
    "newpasswordverify",
    "currentpassword",
    "resetpassword",
    "authpassword",
    "api_key",
    "login_key",
    "passwordsalt",
    "passwordhashtype",
    "passwordbase64",
    "passwordverify",
];

/// Remove credential parameters from a JSON value, at any depth. Java strips the top level of a parameter map; a
/// `UserAccount` value in a screen's data holds the same names as columns, so the nested maps lose them too.
pub(crate) fn strip_credential_parameters(value: &mut serde_json::Value) {
    match value {
        serde_json::Value::Object(map) => {
            map.retain(|key, _| !CREDENTIAL_PARAMETER_NAMES.contains(&key.to_ascii_lowercase().as_str()));
            for nested in map.values_mut() {
                strip_credential_parameters(nested);
            }
        }
        serde_json::Value::Array(items) => {
            for item in items {
                strip_credential_parameters(item);
            }
        }
        _ => {}
    }
}

/// The JSON error response of `err`: its status and client text, and a `Retry-After` when the error says when the
/// client may come back (a tarpit), as Java adds one to every 429.
pub(crate) fn json_error_of(err: &Error) -> WebResponse {
    let status = status_for(err);
    let mut response = json_error(status, &error_text(status, err));
    add_retry_after(&mut response.headers, err);
    response
}

/// [`json_error_of`] into the thread's web slot.
pub(crate) fn send_json_error_of(err: &Error) {
    let status = status_for(err);
    send_json_error(status, &error_text(status, err));
    if let Some(seconds) = err.retry_after() {
        add_header("Retry-After", seconds.to_string());
    }
}

/// A `Retry-After` of `err`'s seconds, when it has some.
pub(crate) fn add_retry_after(headers: &mut Vec<(String, String)>, err: &Error) {
    if let Some(seconds) = err.retry_after() {
        headers.push(("Retry-After".to_string(), seconds.to_string()));
    }
}

pub(crate) fn json_error(status: u16, message: &str) -> WebResponse {
    let mut response = WebResponse::new(status, json_error_body(status, message));
    response
        .headers
        .push(("Content-Type".to_string(), "application/json".to_string()));
    response
}

/// Whether `err` or an error in its source chain is [`ErrorKind::Unavailable`]: the database could not be reached, or
/// the server cannot take the work now.
pub(crate) fn is_unavailable(err: &Error) -> bool {
    if err.kind() == ErrorKind::Unavailable {
        return true;
    }
    let mut source = std::error::Error::source(err);
    while let Some(found) = source {
        if found
            .downcast_ref::<Error>()
            .is_some_and(|context| context.kind() == ErrorKind::Unavailable)
        {
            return true;
        }
        source = found.source();
    }
    false
}

pub(crate) fn early_error(
    factory: &crate::context::ExecutionContextFactory,
    request: &WebRequest,
    status: u16,
    message: &str,
) -> WebResponse {
    finish_response(factory, request, json_error(status, message), false)
}

/// The HTTP status of an error, by its [`ErrorKind`]. A general error is a 500 whatever its message says, unless it
/// was caused by one that is unavailable (no database connection), which is the whole request's: a 503.
pub(crate) fn status_for(err: &Error) -> u16 {
    match err.kind() {
        ErrorKind::General | ErrorKind::RollbackOnly if is_unavailable(err) => 503,
        ErrorKind::Validation | ErrorKind::BadRequest => 400,
        ErrorKind::Conflict => 409,
        ErrorKind::Unprocessable => 422,
        ErrorKind::AuthenticationRequired => 401,
        ErrorKind::Unauthorized => 403,
        ErrorKind::NotFound => 404,
        ErrorKind::MethodNotAllowed => 405,
        ErrorKind::Tarpit => 429,
        ErrorKind::Unavailable => 503,
        ErrorKind::General | ErrorKind::RollbackOnly => 500,
    }
}

#[cfg(any(test, feature = "test-support"))]
thread_local! {
    /// A test's `instance@purpose` for this thread only, so it does not change other tests' instance.
    #[doc(hidden)]
    pub static TEST_PRODUCTION: std::cell::Cell<Option<bool>> = const { std::cell::Cell::new(None) };
}

/// Whether this instance runs with `instance@purpose` production.
pub fn is_production() -> bool {
    #[cfg(any(test, feature = "test-support"))]
    if let Some(production) = TEST_PRODUCTION.with(std::cell::Cell::get) {
        return production;
    }
    crate::context::conf_env::instance_purpose() == "production"
}

/// The text a client gets for `err` sent with `status`. In production a 500's detail, which can hold SQL, file paths,
/// or script source, goes to the log under an error id, and the client gets only the id. Other statuses and other
/// instances get the message; a 500 is logged there too, as Java's `MoquiServlet` logs every internal error. The
/// message is its text only ([`crate::context::client_text`]): a script's stack and the Rust source location are in the
/// log, not the answer.
pub(crate) fn error_text(status: u16, err: &Error) -> String {
    if status != 500 {
        crate::context::client_text(err.message())
    } else if is_production() {
        format!("internal error, id {}", log_error_id(&err.diagnostic()))
    } else {
        tracing::error!("Internal error processing request: {}", err.diagnostic());
        crate::context::client_text(err.message())
    }
}

/// Log `detail` at error level under a new error id, in the form of the host's, and return the id.
pub(crate) fn log_error_id(detail: &dyn std::fmt::Display) -> String {
    static NEXT: std::sync::atomic::AtomicU64 = std::sync::atomic::AtomicU64::new(0);
    let id = format!(
        "{:x}-{:x}",
        jiff::Timestamp::now().as_millisecond(),
        NEXT.fetch_add(1, std::sync::atomic::Ordering::Relaxed)
    );
    tracing::error!("request failed, error id {id}: {detail}");
    id
}

pub(crate) fn record_login_error(message: &str) {
    ExecutionContext::with_current(|ec| ec.message().add_login_error(message.to_string()));
}

#[cfg(test)]
mod tests;
