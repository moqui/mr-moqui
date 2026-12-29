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

//! Outbound HTTP for `remote-rest` services and `http` resource locations.
//!
//! A host may install an [`HttpSender`]; it is used first. Without one, the `http` feature sends
//! with the blocking reqwest [`moqui_lib::http::RestClient`] (the server). Without either, a call
//! fails with "not built into this host". The browser installs a sender over `fetch`
//! (`plans/archive/Wasm.md` W5). Sim denial and URL redaction are the caller's, before [`send`].

use std::fmt;
use std::sync::Arc;

use moqui_lib::error::Error;
#[cfg(feature = "http")]
use moqui_lib::outbound_limits::Limits;
use moqui_lib::sync::InstallSlot;

/// The methods `remote-rest` sends, those of Java's `RestClient.Method`.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Method {
    Get,
    Post,
    Put,
    Patch,
    Delete,
    Head,
    Options,
}

impl Method {
    /// The method for a name such as `put`, ignoring case. `None` when it is not one of these.
    pub fn parse(name: &str) -> Option<Self> {
        match name.trim().to_ascii_uppercase().as_str() {
            "GET" => Some(Self::Get),
            "POST" => Some(Self::Post),
            "PUT" => Some(Self::Put),
            "PATCH" => Some(Self::Patch),
            "DELETE" => Some(Self::Delete),
            "HEAD" => Some(Self::Head),
            "OPTIONS" => Some(Self::Options),
            _ => None,
        }
    }

    pub fn as_str(self) -> &'static str {
        match self {
            Self::Get => "GET",
            Self::Post => "POST",
            Self::Put => "PUT",
            Self::Patch => "PATCH",
            Self::Delete => "DELETE",
            Self::Head => "HEAD",
            Self::Options => "OPTIONS",
        }
    }
}

impl fmt::Display for Method {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(self.as_str())
    }
}

/// One outbound request. `url` is http or https; [`send`] checks the scheme.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Request {
    pub method: Method,
    pub url: String,
    pub headers: Vec<(String, String)>,
    pub body: Option<String>,
    /// The whole call's limit; `None` is the client's default.
    pub timeout: Option<std::time::Duration>,
    /// Refuse a host that is or resolves to an internal address (loopback, private, link-local), redirects included:
    /// for a URL that came from outside, such as a mail's unsubscribe link.
    pub deny_internal: bool,
}

/// Status, body text, and what a binary body and the headers need. A sender that has no bytes or headers leaves them
/// empty, and the body text stands for the bytes.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct Response {
    pub status: u16,
    pub body: String,
    /// The body as received. Empty when the sender did not keep it.
    pub bytes: Vec<u8>,
    /// The response headers, names as sent.
    pub headers: Vec<(String, String)>,
}

/// Whether a stored row's `allowPrivateNetwork` keeps its requests off internal addresses: always for `N`, never for
/// `Y`, and for anything else (empty, an older row, a data file's) on a production instance only, as the remote agent
/// and MCP rows of `moqui-llm` fail closed. A link-local or metadata address is refused even with `Y`
/// (`service::shared_http_client`).
pub fn deny_private_network(allow_private_network: &str) -> bool {
    match allow_private_network.trim() {
        "Y" => false,
        "N" => true,
        _ => crate::web::is_production(),
    }
}

/// Refuse a stored row's `url` whose host is not on the deployer's list (`resource-facade@outbound-hosts`), whatever
/// its `allowPrivateNetwork`: with `Y` its request goes on the client of the conf's own addresses, which has no list.
///
/// # Errors
///
/// A URL that does not parse, or a host that is not on the list.
pub fn check_listed(url: &str) -> Result<(), Error> {
    if !moqui_lib::net::outbound_limited() {
        return Ok(());
    }
    let refusal = match moqui_lib::net::url_parts(url) {
        Some(parts) => moqui_lib::net::outbound_refusal(
            parts.host.as_deref().unwrap_or_default(),
            parts.port.unwrap_or_default(),
            Some(url),
        ),
        None => Some("the URL does not parse".to_string()),
    };
    refusal.map_or(Ok(()), |refusal| Err(Error::new(refusal)))
}

/// Sends a request on the host's transport. A transport failure is an error; an HTTP error status is
/// a [`Response`].
pub trait HttpSender: Send + Sync {
    fn send(&self, request: Request) -> Result<Response, Error>;
}

static SENDER: InstallSlot<dyn HttpSender> = InstallSlot::new();

/// Have the guard against internal addresses hold what it covers to `resource-facade@outbound-hosts`, and every request
/// this process sends to the limits beside it, each read as it is at each request.
pub(crate) fn install_conf() {
    moqui_lib::net::install_outbound_hosts(|| crate::context::conf_env::setting("resource-facade@outbound-hosts"));
    #[cfg(feature = "http")]
    moqui_lib::outbound_limits::install(|| limits_of(&crate::context::conf_env::setting));
}

/// The limits the conf gives (`setting` reads one of its settings). One that is not a number is the shipped one, with a
/// warning the first time it is seen, never no limit.
#[cfg(feature = "http")]
fn limits_of(setting: &dyn Fn(&str) -> String) -> Limits {
    use std::{collections::BTreeSet, sync::Mutex};
    static WARNED: Mutex<BTreeSet<String>> = Mutex::new(BTreeSet::new());
    let limit = |name: &str, shipped: usize| {
        let name = format!("resource-facade@outbound-{name}");
        let text = setting(&name);
        text.trim().parse().unwrap_or_else(|_| {
            let warning = format!("{name} \"{text}\" is not a number: the limit is {shipped}");
            let mut warned = moqui_lib::sync::lock(&WARNED);
            // a few, however often the setting is changed
            if warned.len() < 16 && warned.insert(warning.clone()) {
                tracing::warn!("{warning}");
            }
            shipped
        })
    };
    Limits {
        max_uri_length: limit("max-uri-length", Limits::SHIPPED.max_uri_length),
        max_header_bytes: limit("max-header-bytes", Limits::SHIPPED.max_header_bytes),
        max_connections: limit("max-connections", Limits::SHIPPED.max_connections),
    }
}

/// Use `sender` for every outbound call in this process.
pub fn install_http_sender(sender: Arc<dyn HttpSender>) {
    SENDER.install(sender);
}

/// Remove the installed sender. The `http` feature's client is used again, if built.
pub fn clear_http_sender() {
    SENDER.clear();
}

/// Send `request` on the installed sender, else on reqwest when the `http` feature is built.
///
/// # Errors
///
/// Returns an error when the URL is not http or https, no transport is built into this host, or
/// the transport fails.
pub fn send(mut request: Request) -> Result<Response, Error> {
    if crate::entity::fence::local_active() {
        crate::entity::fence::check_effect(crate::entity::fence::Effect::RemoteCall, "outbound HTTP")?;
    }
    let mut call = ClientCall::start(request.method.as_str(), &request.url);
    call.inject(&mut request.headers);
    let result = send_inner(request);
    match &result {
        Ok(response) => call.status(response.status),
        // the whole chain, the transport's reason with it (a certificate refused, a connection refused) (SEC-OUT-92)
        Err(error) => call.error(&error_chain(error)),
    }
    result
}

/// An error's text and each of its causes', joined by `: `, as the log and the span record a failed call.
fn error_chain(error: &(dyn std::error::Error + 'static)) -> String {
    let mut text = error.to_string();
    let mut source = error.source();
    while let Some(cause) = source {
        let cause_text = cause.to_string();
        if !text.contains(&cause_text) {
            text.push_str(": ");
            text.push_str(&cause_text);
        }
        source = cause.source();
    }
    text
}

/// The CLIENT span and W3C trace headers of one outbound call, for a caller that sends on a client of its own (one that
/// refuses internal addresses, caps the body, or streams) rather than through [`send`] or [`open`]: start it just before
/// sending, put [`ClientCall::headers`] on the request, then give it the status or the error. The span has the method
/// and the [`redacted`] URL, never a header or a query, and finishes when the call is dropped; the call's context is
/// the current one until then, so what is logged while sending joins its trace. With no telemetry the headers still
/// carry the current trace, if any.
pub struct ClientCall {
    span: Option<crate::telemetry::Span>,
    context: Option<crate::telemetry::TraceContext>,
    _trace: crate::telemetry::ContextGuard,
}

impl ClientCall {
    /// Open the span of a call: `method` such as `POST`, `url` as it is sent (only its redacted form is kept).
    pub fn start(method: &str, url: &str) -> Self {
        Self::start_on(crate::telemetry::current(), method, url)
    }

    /// [`start`](Self::start) on a thread with no execution context: `telemetry` is the one the spawning thread had
    /// ([`crate::telemetry::current`]), and its trace is attached here first.
    pub fn start_on(telemetry: Option<std::sync::Arc<crate::telemetry::Telemetry>>, method: &str, url: &str) -> Self {
        let span = telemetry.map(|telemetry| {
            let method = method.to_ascii_uppercase();
            let mut span = telemetry.start_span(&format!("HTTP {method}"), crate::telemetry::SpanKind::Client, None);
            span.set_attribute("http.request.method", moqui_lib::object::Value::String(method));
            span.set_attribute("url.full", moqui_lib::object::Value::String(redacted(url)));
            span
        });
        let context = span
            .as_ref()
            .and_then(crate::telemetry::Span::context)
            .or_else(crate::telemetry::capture);
        let trace = crate::telemetry::attach(context.clone());
        Self {
            span,
            context,
            _trace: trace,
        }
    }

    /// `traceparent`, and `tracestate` when there is one, to send with the request; empty with no trace.
    pub fn headers(&self) -> Vec<(String, String)> {
        let mut headers = Vec::new();
        self.inject(&mut headers);
        headers
    }

    /// Replace any trace headers in `headers` with this call's.
    pub fn inject(&self, headers: &mut Vec<(String, String)>) {
        if let Some(context) = &self.context {
            headers.retain(|(name, _)| {
                !name.eq_ignore_ascii_case("traceparent") && !name.eq_ignore_ascii_case("tracestate")
            });
            headers.push(("traceparent".into(), context.traceparent()));
            if !context.tracestate.is_empty() {
                headers.push(("tracestate".into(), context.tracestate.clone()));
            }
        }
    }

    /// The response's status; a 5xx marks the span an error.
    pub fn status(&mut self, status: u16) {
        if let Some(span) = &mut self.span {
            span.set_attribute(
                "http.response.status_code",
                moqui_lib::object::Value::I64(i64::from(status)),
            );
            if status >= 500 {
                span.set_error("outbound HTTP server error");
            }
        }
    }

    /// Why the call failed: a message with no secret in it, such as an [`Error::message`].
    pub fn error(&mut self, message: &str) {
        if let Some(span) = &mut self.span {
            span.set_error(message);
        }
    }

    /// A response body read after the call returns: the span finishes at its end or on a read error instead.
    pub fn reader(mut self, reader: Box<dyn std::io::Read + Send>) -> Box<dyn std::io::Read + Send> {
        match self.span.take() {
            Some(span) => Box::new(TracedReader {
                reader,
                span: Some(span),
            }),
            None => reader,
        }
    }
}

impl Drop for ClientCall {
    fn drop(&mut self) {
        if let Some(span) = self.span.take() {
            span.finish();
        }
    }
}

fn send_inner(request: Request) -> Result<Response, Error> {
    // Under the read fence nothing goes out this way: remote REST, script and resource HTTP, system sync and messages.
    // A model provider's call goes through `open`, which the fence leaves alone.
    crate::entity::fence::check_effect(
        crate::entity::fence::Effect::RemoteCall,
        &format!("HTTP {} {}", request.method, redacted(&request.url)),
    )?;
    let scheme = request
        .url
        .split_once("://")
        .map(|(scheme, _)| scheme.to_ascii_lowercase());
    if !matches!(scheme.as_deref(), Some("http" | "https")) {
        return Err(Error::new(format!(
            "URL {} must be http or https",
            redacted(&request.url)
        )));
    }
    // a spec's HTTP fixtures answer before any transport (service::http_fixtures)
    if let Some(answer) = crate::service::http_fixtures::intercept(&request) {
        return answer;
    }
    // a test run with the fixtures off sends nothing to the network
    if let Some(refused) = crate::service::http_fixtures::network_refusal(&request.url) {
        return Err(refused);
    }
    if let Some(sender) = SENDER.get() {
        return sender.send(request);
    }
    send_default(request)
}

/// The shared client's behavior ([`crate::service::shared_http_client`]), but refusing internal addresses.
#[cfg(feature = "http")]
fn denying_internal() -> &'static moqui_lib::http::RestClient {
    static CLIENT: std::sync::OnceLock<moqui_lib::http::RestClient> = std::sync::OnceLock::new();
    CLIENT.get_or_init(|| moqui_lib::http::RestClient::new().deny_internal_addresses(true))
}

/// [`send`] on the built-in transport, past any installed sender: for a test sender that answers some addresses and
/// passes the others on.
#[cfg(feature = "http")]
pub fn send_default(request: Request) -> Result<Response, Error> {
    let method = match request.method {
        Method::Get => moqui_lib::http::Method::Get,
        Method::Post => moqui_lib::http::Method::Post,
        Method::Put => moqui_lib::http::Method::Put,
        Method::Patch => moqui_lib::http::Method::Patch,
        Method::Delete => moqui_lib::http::Method::Delete,
        Method::Head => moqui_lib::http::Method::Head,
        Method::Options => moqui_lib::http::Method::Options,
    };
    let client = if request.deny_internal {
        denying_internal()
    } else {
        crate::service::shared_http_client()
    };
    let mut call = client.request(method, request.url);
    let content_type = request
        .headers
        .iter()
        .find(|(name, _)| name.eq_ignore_ascii_case("content-type"))
        .map(|(_, value)| value.clone());
    for (name, value) in request.headers {
        call = call.header(name, value);
    }
    if let Some(body) = request.body {
        call = call.text(content_type.as_deref().unwrap_or("text/plain"), body);
    }
    if let Some(timeout) = request.timeout {
        call = call.timeout(timeout);
    }
    // The caller already applied the sim predicate.
    let response = call.send(false)?;
    Ok(Response {
        status: response.status(),
        body: response.body().to_string(),
        bytes: response.bytes().to_vec(),
        headers: response.response_headers().to_vec(),
    })
}

#[cfg(not(feature = "http"))]
pub fn send_default(request: Request) -> Result<Response, Error> {
    Err(Error::new(format!(
        "HTTP {} {} is not built into this host",
        request.method,
        redacted(&request.url)
    )))
}

/// A request whose response body is read as it is passed on ([`open`]), such as a proxy's: the body is bytes, sent as
/// they are with the headers given.
#[derive(Debug, Clone)]
pub struct OpenRequest {
    pub method: Method,
    pub url: String,
    pub headers: Vec<(String, String)>,
    pub body: Option<bytes::Bytes>,
    /// The whole exchange's limit, the body's read included; `None` is the client's default.
    pub timeout: Option<std::time::Duration>,
    /// Whether a redirect is followed (to the same host); a proxy passes the 3xx on instead.
    pub follow_redirects: bool,
    /// Refuse a host that is or resolves to an internal address (loopback, private, link-local), redirects included, as
    /// [`Request::deny_internal`]. Without it a link-local or metadata address is still refused.
    pub deny_internal: bool,
    /// How long the connection may take to open, within `timeout`; `None` is the client's (10 seconds). A model
    /// endpoint's `connect-timeout-seconds`.
    pub connect_timeout: Option<std::time::Duration>,
}

/// The status and headers of an [`open`] response, and its body still to be read.
pub struct OpenResponse {
    pub status: u16,
    pub headers: Vec<(String, String)>,
    /// The body's length when the server said it.
    pub length: Option<u64>,
    pub reader: Box<dyn std::io::Read + Send>,
}

/// Send `request` and return once the response headers are in, its body a reader. An installed [`HttpSender`] has no
/// streaming: its whole response is the reader, and a body that is not UTF-8 text goes to it lossily.
///
/// # Errors
///
/// Returns an error when the URL is not http or https, no transport is built into this host, or the transport fails
/// before the response headers.
pub fn open(request: OpenRequest) -> Result<OpenResponse, Error> {
    open_with_abort(request, None)
}

/// [`open`], stopped by `abort` when one is given: once it is set the request is dropped and its connection closed,
/// before the response headers or in the body, and the open or the body's read fails (`RestClient::open_abortable`). An
/// installed [`HttpSender`] or a spec's HTTP fixture answers whole, and ignores it.
///
/// # Errors
///
/// As [`open`], and when `abort` was set before the response headers.
pub fn open_with_abort(
    mut request: OpenRequest,
    abort: Option<&moqui_lib::sync::Abort>,
) -> Result<OpenResponse, Error> {
    if crate::entity::fence::local_active() {
        crate::entity::fence::check_effect(crate::entity::fence::Effect::RemoteCall, "outbound HTTP")?;
    }
    let mut call = ClientCall::start(request.method.as_str(), &request.url);
    call.inject(&mut request.headers);
    match open_inner(request, abort) {
        Ok(mut response) => {
            call.status(response.status);
            response.reader = call.reader(response.reader);
            Ok(response)
        }
        Err(error) => {
            call.error(error.message());
            Err(error)
        }
    }
}

struct TracedReader {
    reader: Box<dyn std::io::Read + Send>,
    span: Option<crate::telemetry::Span>,
}

impl std::io::Read for TracedReader {
    fn read(&mut self, buffer: &mut [u8]) -> std::io::Result<usize> {
        let result = self.reader.read(buffer);
        match &result {
            Ok(0) if !buffer.is_empty() => {
                if let Some(span) = self.span.take() {
                    span.finish();
                }
            }
            Err(error) => {
                if let Some(mut span) = self.span.take() {
                    span.set_error(&error.to_string());
                    span.finish();
                }
            }
            _ => {}
        }
        result
    }
}

fn open_inner(request: OpenRequest, abort: Option<&moqui_lib::sync::Abort>) -> Result<OpenResponse, Error> {
    let scheme = request
        .url
        .split_once("://")
        .map(|(scheme, _)| scheme.to_ascii_lowercase());
    if !matches!(scheme.as_deref(), Some("http" | "https")) {
        return Err(Error::new(format!(
            "URL {} must be http or https",
            redacted(&request.url)
        )));
    }
    // a spec's HTTP fixtures answer before any transport (service::http_fixtures)
    if crate::service::http_fixtures::intercept_enabled() {
        let whole = Request {
            method: request.method,
            url: request.url.clone(),
            headers: request.headers.clone(),
            body: request
                .body
                .as_ref()
                .map(|body| String::from_utf8_lossy(body).into_owned()),
            timeout: request.timeout,
            deny_internal: request.deny_internal,
        };
        if let Some(answer) = crate::service::http_fixtures::intercept(&whole) {
            return answer.map(whole_response);
        }
    }
    // a test run with the fixtures off sends nothing to the network
    if let Some(refused) = crate::service::http_fixtures::network_refusal(&request.url) {
        return Err(refused);
    }
    if let Some(sender) = SENDER.get() {
        let response = sender.send(Request {
            method: request.method,
            url: request.url,
            headers: request.headers,
            body: request.body.map(|body| String::from_utf8_lossy(&body).into_owned()),
            timeout: request.timeout,
            deny_internal: request.deny_internal,
        })?;
        return Ok(whole_response(response));
    }
    open_default(request, abort)
}

/// A whole response, from an installed sender or a fixture, as an [`open`] response read from memory.
fn whole_response(response: Response) -> OpenResponse {
    let bytes = if response.bytes.is_empty() {
        response.body.into_bytes()
    } else {
        response.bytes
    };
    OpenResponse {
        status: response.status,
        headers: response.headers,
        length: Some(bytes.len() as u64),
        reader: Box::new(std::io::Cursor::new(bytes)),
    }
}

#[cfg(feature = "http")]
fn open_default(request: OpenRequest, abort: Option<&moqui_lib::sync::Abort>) -> Result<OpenResponse, Error> {
    /// A client that passes a redirect back instead of following it, never to a link-local or metadata address, as the
    /// shared client.
    fn not_following() -> &'static moqui_lib::http::RestClient {
        static CLIENT: std::sync::OnceLock<moqui_lib::http::RestClient> = std::sync::OnceLock::new();
        CLIENT.get_or_init(|| {
            moqui_lib::http::RestClient::new()
                .deny_link_local_addresses(true)
                .redirects(0, false)
        })
    }
    /// [`not_following`], refusing every internal address.
    fn not_following_denying_internal() -> &'static moqui_lib::http::RestClient {
        static CLIENT: std::sync::OnceLock<moqui_lib::http::RestClient> = std::sync::OnceLock::new();
        CLIENT.get_or_init(|| {
            moqui_lib::http::RestClient::new()
                .deny_internal_addresses(true)
                .redirects(0, false)
        })
    }
    let method = match request.method {
        Method::Get => moqui_lib::http::Method::Get,
        Method::Post => moqui_lib::http::Method::Post,
        Method::Put => moqui_lib::http::Method::Put,
        Method::Patch => moqui_lib::http::Method::Patch,
        Method::Delete => moqui_lib::http::Method::Delete,
        Method::Head => moqui_lib::http::Method::Head,
        Method::Options => moqui_lib::http::Method::Options,
    };
    let shared = match (request.follow_redirects, request.deny_internal) {
        (true, false) => crate::service::shared_http_client(),
        (true, true) => denying_internal(),
        (false, false) => not_following(),
        (false, true) => not_following_denying_internal(),
    };
    let own;
    let client = match request.connect_timeout {
        Some(connect) => {
            own = with_connect_timeout(request.follow_redirects, request.deny_internal, connect);
            own.as_ref()
        }
        None => shared,
    };
    let request = moqui_lib::http::OpenRequest {
        method,
        url: request.url,
        headers: request.headers,
        body: request.body,
        timeout: request.timeout,
    };
    let opened = match abort {
        Some(abort) => client.open_abortable(request, abort)?,
        None => client.open(request)?,
    };
    Ok(OpenResponse {
        status: opened.status,
        headers: opened.headers,
        length: opened.length,
        reader: opened.reader,
    })
}

/// A client as [`open_default`]'s shared one for `follow_redirects` and `deny_internal`, whose connections have `connect`
/// to open: one for each timeout in use, as reqwest sets the connect timeout on the client, not the request.
#[cfg(feature = "http")]
fn with_connect_timeout(
    follow_redirects: bool,
    deny_internal: bool,
    connect: std::time::Duration,
) -> Arc<moqui_lib::http::RestClient> {
    type Clients = std::collections::HashMap<(bool, bool, std::time::Duration), Arc<moqui_lib::http::RestClient>>;
    static CLIENTS: std::sync::OnceLock<std::sync::Mutex<Clients>> = std::sync::OnceLock::new();
    let mut clients = CLIENTS
        .get_or_init(Default::default)
        .lock()
        .unwrap_or_else(std::sync::PoisonError::into_inner);
    // a timeout changed on an endpoint row leaves its old client unused: past a few, start over
    if clients.len() >= 32 {
        clients.clear();
    }
    clients
        .entry((follow_redirects, deny_internal, connect))
        .or_insert_with(|| {
            let mut client = moqui_lib::http::RestClient::new();
            client = if deny_internal {
                client.deny_internal_addresses(true)
            } else {
                client.deny_link_local_addresses(true)
            };
            if !follow_redirects {
                client = client.redirects(0, false);
            }
            Arc::new(client.connect_timeout(connect))
        })
        .clone()
}

#[cfg(not(feature = "http"))]
fn open_default(request: OpenRequest, _abort: Option<&moqui_lib::sync::Abort>) -> Result<OpenResponse, Error> {
    Err(Error::new(format!(
        "HTTP {} {} is not built into this host",
        request.method,
        redacted(&request.url)
    )))
}

/// The standard reason phrase of an HTTP status; the transport does not pass the server's own.
pub fn reason_phrase(status: u16) -> &'static str {
    match status {
        100 => "Continue",
        200 => "OK",
        201 => "Created",
        202 => "Accepted",
        204 => "No Content",
        301 => "Moved Permanently",
        302 => "Found",
        304 => "Not Modified",
        307 => "Temporary Redirect",
        308 => "Permanent Redirect",
        400 => "Bad Request",
        401 => "Unauthorized",
        403 => "Forbidden",
        404 => "Not Found",
        405 => "Method Not Allowed",
        406 => "Not Acceptable",
        408 => "Request Timeout",
        409 => "Conflict",
        410 => "Gone",
        413 => "Payload Too Large",
        415 => "Unsupported Media Type",
        422 => "Unprocessable Entity",
        429 => "Too Many Requests",
        500 => "Internal Server Error",
        501 => "Not Implemented",
        502 => "Bad Gateway",
        503 => "Service Unavailable",
        504 => "Gateway Timeout",
        _ => "",
    }
}

/// `scheme://host/path` with no user, password, query, or fragment, for messages and logs.
#[cfg(feature = "http")]
pub fn redacted(url: &str) -> String {
    moqui_lib::http::redacted(url)
}

/// Whether `url` is at or under the base URL `base` (`moqui_lib::http::url_under_base`: the same scheme, host and port,
/// a path at or below the base's).
#[cfg(feature = "http")]
pub fn url_under_base(url: &str, base: &str) -> bool {
    moqui_lib::http::url_under_base(url, base)
}

/// Without the URL parser no URL is taken as under a base: no HTTP is built into this host either.
#[cfg(not(feature = "http"))]
pub fn url_under_base(_url: &str, _base: &str) -> bool {
    false
}

/// `scheme://host/path` with no user, password, query, or fragment, for messages and logs.
#[cfg(not(feature = "http"))]
pub fn redacted(url: &str) -> String {
    let Some((scheme, rest)) = url.split_once("://") else {
        return "(invalid URL)".to_string();
    };
    let rest = rest.split(['?', '#']).next().unwrap_or("");
    let (authority, path) = match rest.find('/') {
        Some(at) => (&rest[..at], &rest[at..]),
        None => (rest, "/"),
    };
    let host = authority.rsplit_once('@').map_or(authority, |(_, host)| host);
    if host.is_empty() {
        return "(invalid URL)".to_string();
    }
    format!("{}://{host}{path}", scheme.to_ascii_lowercase())
}

#[cfg(all(test, not(feature = "http")))]
mod tests {
    use super::redacted;

    #[test]
    fn redacted_drops_credentials_query_and_fragment() {
        assert_eq!(
            redacted("https://user:pw@example.test:8443/a/b?token=x#frag"),
            "https://example.test:8443/a/b"
        );
        assert_eq!(redacted("http://example.test"), "http://example.test/");
        assert_eq!(redacted("not a url"), "(invalid URL)");
    }
}

#[cfg(all(test, feature = "http"))]
mod http_tests {
    use super::{send_default, Method, Request};

    /// `deny_internal` sends on the client that refuses internal addresses, before any socket.
    #[test]
    fn deny_internal_refuses_an_internal_address() {
        let request = |deny_internal| Request {
            method: Method::Post,
            url: "http://127.0.0.1:1/unsubscribe".to_string(),
            headers: Vec::new(),
            body: None,
            timeout: Some(std::time::Duration::from_secs(2)),
            deny_internal,
        };
        let denied = send_default(request(true)).unwrap_err();
        assert!(denied.message().contains("internal address"), "{denied}");
        // the shared client tries it (and finds nothing listening on port 1)
        let tried = send_default(request(false)).unwrap_err();
        assert!(!tried.message().contains("internal address"), "{tried}");
        // the shared client never goes to a link-local or metadata address
        let metadata = Request {
            url: "http://169.254.169.254/latest/meta-data".to_string(),
            ..request(false)
        };
        let refused = send_default(metadata).unwrap_err();
        assert!(refused.message().contains("link-local address"), "{refused}");
    }

    /// ASVS 4.2.5, 13.2.6: a limit of the conf that is not a number is the shipped one, never none; 0 is none, as the conf
    /// says. The shipped ones are the conf's.
    #[test]
    fn an_outbound_limit_that_is_not_a_number_is_the_shipped_one() {
        use moqui_lib::outbound_limits::Limits;
        for bad in ["", "16k", "-1", "1e3"] {
            assert_eq!(super::limits_of(&|_| bad.to_string()), Limits::SHIPPED, "{bad}");
        }
        assert_eq!(super::limits_of(&|_| " 0 ".to_string()), Limits::default());
        let conf = std::fs::read_to_string(crate::context::framework_dir().join("conf/MoquiDefaultConf.xml")).unwrap();
        for (name, shipped) in [
            ("max-uri-length", Limits::SHIPPED.max_uri_length),
            ("max-header-bytes", Limits::SHIPPED.max_header_bytes),
            ("max-connections", Limits::SHIPPED.max_connections),
        ] {
            assert!(conf.contains(&format!("outbound-{name}=\"{shipped}\"")), "{name}");
        }
    }

    /// ASVS 1.3.6: with `resource-facade@outbound-hosts` set, a request whose address a user or a row gave
    /// (`deny_internal`) goes to a listed host alone, and to a listed one only when it is not internal; one to an address
    /// of the conf's is not held to it. With no list any public address is taken.
    #[test]
    fn a_request_under_the_guard_goes_only_to_a_listed_host() {
        super::install_conf();
        let refusal = |hosts: &str, url: &str, deny_internal| {
            let context = crate::context::ExecutionContextFactory::test_context_in(
                &format!(r#"<moqui-conf><resource-facade outbound-hosts="{hosts}"/></moqui-conf>"#),
                crate::service::ServicePools::idle(),
                crate::context::framework_dir(),
            );
            let _entered = context.enter();
            let request = Request {
                method: Method::Get,
                url: url.to_string(),
                headers: Vec::new(),
                body: None,
                timeout: Some(std::time::Duration::from_secs(2)),
                deny_internal,
            };
            send_default(request).map(|_| ()).unwrap_err().message().to_string()
        };
        let unlisted = "is not one of the hosts";
        // refused before any lookup: the name does not exist
        let denied = refusal("api.example.com", "https://other.invalid/x", true);
        assert!(
            denied.contains(unlisted) && denied.contains("other.invalid"),
            "{denied}"
        );
        // the controls: no list, a listed host (its lookup fails, or it is an internal address), and a request the guard
        // does not cover
        for (hosts, url, deny) in [
            ("", "https://other.invalid/x", true),
            ("*.invalid", "https://other.invalid/x", true),
            ("127.0.0.1:1", "http://127.0.0.1:1/x", true),
            ("api.example.com", "http://127.0.0.1:1/x", false),
        ] {
            let tried = refusal(hosts, url, deny);
            assert!(!tried.contains(unlisted), "{hosts} {url}: {tried}");
        }
        assert!(refusal("127.0.0.1:1", "http://127.0.0.1:1/x", true).contains("internal address"));
    }

    /// [`super::open`]'s transport with `deny_internal` refuses an internal address before any socket, whether it
    /// follows redirects or not; without it neither client goes to a link-local or metadata address (SEC-SCR-07: the
    /// client that follows no redirect had no guard).
    #[test]
    fn open_refuses_internal_addresses_when_asked_and_link_local_always() {
        let request = |url: &str, follow_redirects, deny_internal| super::OpenRequest {
            method: Method::Get,
            url: url.to_string(),
            headers: Vec::new(),
            body: None,
            timeout: Some(std::time::Duration::from_secs(2)),
            follow_redirects,
            deny_internal,
            connect_timeout: None,
        };
        let refusal = |request| match super::open_default(request, None) {
            Ok(_) => String::from("answered"),
            Err(err) => err.message().to_string(),
        };
        for follow in [true, false] {
            let denied = refusal(request("http://127.0.0.1:1/x", follow, true));
            assert!(denied.contains("internal address"), "follow {follow}: {denied}");
            // the client tries it (and finds nothing listening on port 1)
            let tried = refusal(request("http://127.0.0.1:1/x", follow, false));
            assert!(!tried.contains("internal address"), "follow {follow}: {tried}");
            let metadata = refusal(request("http://169.254.169.254/latest/meta-data", follow, false));
            assert!(metadata.contains("link-local address"), "follow {follow}: {metadata}");
        }
    }

    /// A request's `connect_timeout` bounds the connection's opening, within the whole exchange's `timeout`: a model
    /// endpoint's `connect-timeout-seconds`. The address is one that drops what is sent to it, so the connect hangs;
    /// a network that refuses it at once ends sooner still.
    #[test]
    fn a_connection_that_does_not_open_ends_at_the_connect_timeout() {
        if !super::without_proxy() {
            return;
        }
        let started = std::time::Instant::now();
        let error = super::open_default(
            super::OpenRequest {
                method: Method::Get,
                url: "http://10.255.255.1:81/".to_string(),
                headers: Vec::new(),
                body: None,
                timeout: Some(std::time::Duration::from_secs(30)),
                follow_redirects: false,
                deny_internal: false,
                connect_timeout: Some(std::time::Duration::from_millis(500)),
            },
            None,
        )
        .err()
        .expect("nothing answers there");
        let took = started.elapsed();
        assert!(took < std::time::Duration::from_secs(5), "took {took:?}: {error}");
    }

    /// A row's `allowPrivateNetwork`: N denies, Y allows, and anything else denies on production only (SEC-OUT-02).
    #[test]
    fn a_row_that_does_not_say_y_is_denied_on_production() {
        let rule = |production: bool, value: &str| {
            crate::web::TEST_PRODUCTION.with(|flag| flag.set(Some(production)));
            let deny = super::deny_private_network(value);
            crate::web::TEST_PRODUCTION.with(|flag| flag.set(None));
            deny
        };
        for production in [true, false] {
            assert!(rule(production, "N"));
            assert!(!rule(production, "Y"));
        }
        assert!(rule(true, ""));
        assert!(rule(true, "y"));
        assert!(!rule(false, ""));
    }
}

/// For a test that a proxy would answer in the place of the address it calls: whether the test goes on in this process.
/// With a proxy named in the environment, which our clients use, it runs again in a process with none, and this is false.
#[cfg(any(test, feature = "test-support"))]
#[doc(hidden)]
pub fn without_proxy() -> bool {
    const PROXIES: [&str; 4] = ["HTTP_PROXY", "http_proxy", "ALL_PROXY", "all_proxy"];
    if PROXIES.iter().all(|name| std::env::var_os(name).is_none()) {
        return true;
    }
    let thread = std::thread::current();
    let test = thread.name().expect("libtest names a test's thread for the test");
    let mut child = std::process::Command::new(std::env::current_exe().unwrap());
    child.args([test, "--exact", "--nocapture"]);
    for name in PROXIES {
        child.env_remove(name);
    }
    let output = child.output().expect("run the test in a process with no proxy");
    let text = format!(
        "{}{}",
        String::from_utf8_lossy(&output.stdout),
        String::from_utf8_lossy(&output.stderr)
    );
    assert!(
        output.status.success() && text.contains("1 passed"),
        "{test} with no proxy: {text}"
    );
    false
}

/// A stub server that keeps what each request sent, and a traced request to run calls in, for the tests of callers that
/// send on a client of their own ([`ClientCall`]).
#[cfg(all(any(test, feature = "test-support"), feature = "http", feature = "telemetry"))]
#[doc(hidden)]
pub mod trace_tests {
    use std::io::{Read, Write};
    use std::sync::{mpsc, Arc, Mutex};

    use crate::context::ExecutionContextFactory;
    use crate::entity::document::Document;
    use crate::telemetry::{Exporter, SpanKind, TraceContext};

    /// `http://127.0.0.1:<port>` of a server that answers every request `200 {}`, and the head of each request it got,
    /// lowercased.
    pub fn stub() -> (String, mpsc::Receiver<String>) {
        let listener = std::net::TcpListener::bind("127.0.0.1:0").unwrap();
        let address = format!("http://{}", listener.local_addr().unwrap());
        let (sender, receiver) = mpsc::channel();
        std::thread::spawn(move || {
            for stream in listener.incoming() {
                let Ok(mut stream) = stream else { return };
                let mut read = Vec::new();
                let mut buffer = [0_u8; 4096];
                while !read.windows(4).any(|window| window == b"\r\n\r\n") {
                    match stream.read(&mut buffer) {
                        Ok(0) | Err(_) => break,
                        Ok(count) => read.extend_from_slice(&buffer[..count]),
                    }
                }
                let _ = sender.send(String::from_utf8_lossy(&read).to_ascii_lowercase());
                let _ = stream.write_all(
                    b"HTTP/1.1 200 OK\r\nContent-Type: application/json\r\nContent-Length: 2\r\nConnection: close\r\n\r\n{}",
                );
            }
        });
        (address, receiver)
    }

    #[derive(Default)]
    struct Memory(Mutex<Vec<Document>>);
    impl Exporter for Memory {
        fn export(&self, index: &str, documents: Vec<Document>) -> Result<usize, moqui_lib::error::Error> {
            let count = documents.len();
            if index == "otel_spans" {
                self.0.lock().unwrap().extend(documents);
            }
            Ok(count)
        }
    }

    /// Run `calls` in a sampled SERVER span; its context, and the spans exported.
    pub fn traced(calls: impl FnOnce()) -> (TraceContext, Vec<Document>) {
        let ctx =
            ExecutionContextFactory::test_context_with_conf("<moqui-conf><telemetry sample-ratio=\"1\"/></moqui-conf>");
        let telemetry = crate::telemetry::for_factory(ctx.factory());
        let memory = Arc::new(Memory::default());
        telemetry.set_exporter(memory.clone());
        let context;
        {
            let _entered = ctx.enter();
            let root = telemetry.start_span("GET", SpanKind::Server, None);
            context = root.context().unwrap();
            {
                let _trace = crate::telemetry::attach(root.context());
                calls();
            }
            root.finish();
        }
        telemetry.flush();
        let spans = memory.0.lock().unwrap().clone();
        telemetry.shutdown();
        (context, spans)
    }

    /// The CLIENT span of the request whose head is `head`: a child of `root` whose id is the request's `traceparent`,
    /// with the method, the redacted URL `url`, and the status 200.
    pub fn assert_client_span(root: &TraceContext, spans: &[Document], head: &str, method: &str, url: &str) {
        let parent = head
            .lines()
            .find_map(|line| line.strip_prefix("traceparent:"))
            .and_then(|value| TraceContext::extract(value.trim(), ""))
            .unwrap_or_else(|| panic!("no traceparent in {head}"));
        assert_eq!(parent.trace_id, root.trace_id, "{head}");
        let text = |span: &Document, key: &str| {
            span.get(key)
                .map(moqui_lib::object::to_plain_string)
                .unwrap_or_default()
        };
        let span = spans
            .iter()
            .find(|span| parent.span_id == text(span, "span_id"))
            .unwrap_or_else(|| panic!("no span {} in {spans:?}", parent.span_id));
        assert_eq!(text(span, "kind"), "CLIENT", "{span:?}");
        assert_eq!(text(span, "name"), format!("HTTP {method}"), "{span:?}");
        assert_eq!(text(span, "parent_span_id"), root.span_id.to_string(), "{span:?}");
        assert_eq!(text(span, "http.request.method"), method, "{span:?}");
        assert_eq!(text(span, "url.full"), url, "{span:?}");
        assert_eq!(text(span, "http.response.status_code"), "200", "{span:?}");
    }

    /// A call on a client of its own, not [`super::send`], has its CLIENT span and sends its `traceparent`; the span
    /// keeps no query.
    #[test]
    fn a_client_call_sends_its_trace_and_records_a_client_span() {
        let (address, requests) = stub();
        let url = format!("{address}/hook?secret=s3cr3t");
        let (root, spans) = traced(|| {
            let mut call = super::ClientCall::start("post", &url);
            let client = moqui_lib::http::RestClient::new();
            let mut request = client.post(&url).text("text/plain", "x");
            for (name, value) in call.headers() {
                request = request.header(name, value);
            }
            call.status(request.send(false).unwrap().status());
        });
        let head = requests.recv_timeout(std::time::Duration::from_secs(5)).unwrap();
        assert_client_span(&root, &spans, &head, "POST", &format!("{address}/hook"));
        assert!(!format!("{spans:?}").contains("s3cr3t"), "{spans:?}");
    }
}

#[cfg(test)]
mod error_chain_tests {
    /// SEC-OUT-92: a failed call's log and span text has the transport's reason, not only that the request failed.
    #[test]
    fn a_failed_calls_text_has_its_cause() {
        let cause = std::io::Error::other("invalid peer certificate: UnknownIssuer");
        let error = moqui_lib::error::Error::new("HTTP POST https://remote.example/x failed").with_source(cause);
        let text = super::error_chain(&error);
        assert!(text.contains("failed") && text.contains("UnknownIssuer"), "{text}");
    }
}
