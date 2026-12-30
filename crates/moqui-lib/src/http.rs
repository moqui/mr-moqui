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

//! Blocking HTTP. No `ExecutionContext`.
//!
//! [`sim_allows_http`] is a pure function. The caller passes `sim`.
//! `allow_in_sim` defaults to false, so a sim call is denied. There is no
//! provider allow-list. A denied call returns before a [`PreparedRequest`]
//! exists. The first [`Call::send`] builds a `reqwest::blocking` client,
//! which runs its own runtime on its own thread.
//!
//! [`RestClient::open_abortable`] is the one call that is not blocking reqwest:
//! a caller must be able to stop waiting and close the connection (a model
//! server works on a request until its connection closes), which the blocking
//! client cannot do. It sends with the async client, built with the same
//! settings, as a task on a current-thread runtime this module starts on a
//! thread of its own (`moqui-http-abortable`), and the caller's thread waits for
//! the task's answer on a channel, checking its [`Abort`] every 100 ms; once the
//! abort is set the task is dropped, which closes the connection. Each read of
//! its body is such a task too.
//!
//! Call it from a framework worker or a `spawn_blocking` thread, never from an
//! async task. On a Tokio worker a debug build panics (reqwest's check) and a
//! release build blocks the worker for the whole request. There is no guard
//! here, because Tokio does not say whether blocking is allowed on a thread and
//! a check for "inside a runtime" would also refuse `spawn_blocking`.
//!
//! TLS certificates and host names are verified. Java `RestClient` trusts any
//! certificate; a remote with a self-signed certificate needs it trusted at the OS.

use std::fmt;
use std::sync::OnceLock;
use std::time::Duration;

use reqwest::header::{HeaderName, HeaderValue};
use serde::Serialize;

use crate::error::Error;
use crate::outbound_limits::{self, HeldBody, Limits, Slot, Slots};
use crate::sync::{lock, Abort};

const DEFAULT_TIMEOUT: Duration = Duration::from_secs(30);
const CONNECT_TIMEOUT: Duration = Duration::from_secs(10);
/// Largest response body read by default. A larger one is an error, not a truncated body, unless
/// [`RestClient::truncate_body`].
const MAX_RESPONSE_BYTES: u64 = 16 * 1024 * 1024;
const MAX_REDIRECTS: usize = 5;

/// Whether an outbound call is allowed.
///
/// `sim` is supplied by the caller. This does not look up a Moqui context.
/// The call is allowed when `sim` is false. When `sim` is true it is denied
/// unless `allow_in_sim` is true.
fn sim_allows_http(sim: bool, allow_in_sim: bool) -> bool {
    !sim || allow_in_sim
}

/// HTTP method this client sends.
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
    /// The method for a name such as `put`, ignoring case. `None` when it is not one this client sends.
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

    fn as_str(self) -> &'static str {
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

    fn as_reqwest(self) -> reqwest::Method {
        match self {
            Self::Get => reqwest::Method::GET,
            Self::Post => reqwest::Method::POST,
            Self::Put => reqwest::Method::PUT,
            Self::Patch => reqwest::Method::PATCH,
            Self::Delete => reqwest::Method::DELETE,
            Self::Head => reqwest::Method::HEAD,
            Self::Options => reqwest::Method::OPTIONS,
        }
    }
}

impl fmt::Display for Method {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(self.as_str())
    }
}

/// Method, URL, headers, and body assembled before any socket is opened.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct PreparedRequest {
    method: Method,
    url: String,
    headers: Vec<(String, String)>,
    body: Option<String>,
    timeout: Duration,
    /// This request's own bound on the response body, below the client's ([`Call::max_response_bytes`]).
    max_response_bytes: Option<u64>,
}

impl PreparedRequest {
    pub fn method(&self) -> Method {
        self.method
    }

    pub fn url(&self) -> &str {
        &self.url
    }

    pub fn headers(&self) -> &[(String, String)] {
        &self.headers
    }

    pub fn body(&self) -> Option<&str> {
        self.body.as_deref()
    }

    pub fn timeout(&self) -> Duration {
        self.timeout
    }
}

/// Status code and response body text.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct RestResponse {
    status: u16,
    body: String,
    bytes: Vec<u8>,
    headers: Vec<(String, String)>,
}

impl RestResponse {
    pub fn status(&self) -> u16 {
        self.status
    }

    pub fn body(&self) -> &str {
        &self.body
    }

    /// The body as received, for a body that is not text.
    pub fn bytes(&self) -> &[u8] {
        &self.bytes
    }

    /// The response headers, names as the server sent them.
    pub fn response_headers(&self) -> &[(String, String)] {
        &self.headers
    }
}

/// A request for [`RestClient::open`]: the body as bytes, sent as they are with the headers given.
#[derive(Debug, Clone)]
pub struct OpenRequest {
    pub method: Method,
    pub url: String,
    pub headers: Vec<(String, String)>,
    pub body: Option<bytes::Bytes>,
    /// The whole exchange's limit, the body's read included; `None` is the client's.
    pub timeout: Option<Duration>,
}

/// The status and headers of a response whose body is still to be read.
pub struct OpenResponse {
    pub status: u16,
    pub headers: Vec<(String, String)>,
    /// The `Content-Length`, when the server sent one and the body is not compressed.
    pub length: Option<u64>,
    pub reader: Box<dyn std::io::Read + Send>,
}

impl std::fmt::Debug for OpenResponse {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("OpenResponse")
            .field("status", &self.status)
            .field("headers", &self.headers)
            .field("length", &self.length)
            .finish_non_exhaustive()
    }
}

/// Reusable blocking client. The reqwest runtime starts on the first send.
#[derive(Debug)]
pub struct RestClient {
    timeout: Duration,
    guard: AddressGuard,
    max_response_bytes: u64,
    truncate_body: bool,
    max_redirects: usize,
    redirect_any_host: bool,
    /// Every request goes over https ([`https_only`](Self::https_only)).
    https_only: bool,
    connect_timeout: Duration,
    unix_socket: Option<std::path::PathBuf>,
    /// No proxy named in the environment is used ([`no_proxy`](Self::no_proxy)).
    no_proxy: bool,
    root_certificates: Option<Vec<u8>>,
    /// The root certificates are the only ones trusted, not added to the system's.
    only_root_certificates: bool,
    client_identity: Option<ClientIdentity>,
    /// The process's limits on what is sent, read at each request ([`crate::outbound_limits`]).
    limits: fn() -> Limits,
    /// The requests open now, which `limits` bounds.
    slots: &'static Slots,
    transport: OnceLock<reqwest::blocking::Client>,
    /// The async client of [`open_abortable`](Self::open_abortable), with the same settings.
    abortable_transport: OnceLock<reqwest::Client>,
}

/// A client certificate and its private key, PEM. Its `Debug` shows neither.
struct ClientIdentity(Vec<u8>);

impl fmt::Debug for ClientIdentity {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str("ClientIdentity(..)")
    }
}

impl Default for RestClient {
    fn default() -> Self {
        Self::new()
    }
}

/// The client of `$client`'s settings, built from `$builder`: a blocking or an async reqwest builder, which have the same
/// methods. Returns from the calling function on an error.
macro_rules! configured {
    ($client:expr, $builder:expr) => {{
        let settings = $client;
        let mut builder = $builder
            .timeout(settings.timeout)
            .connect_timeout(settings.connect_timeout)
            .redirect(redirect_policy(
                settings.max_redirects,
                settings.redirect_any_host,
                settings.guard,
            ));
        match settings.guard {
            AddressGuard::Off => {}
            // A proxy named in the environment stays in use here: the name is then the proxy's to resolve, and only an
            // address written out is checked.
            AddressGuard::LinkLocal | AddressGuard::Private => {
                builder = builder.dns_resolver(std::sync::Arc::new(NotLinkLocal));
            }
            AddressGuard::Internal | AddressGuard::Public => {
                builder = builder.no_proxy().dns_resolver(std::sync::Arc::new(PublicOnly))
            }
            AddressGuard::Inside => builder = builder.no_proxy().dns_resolver(std::sync::Arc::new(InsideOnly)),
        }
        if settings.no_proxy {
            builder = builder.no_proxy();
        }
        if let Some(path) = &settings.unix_socket {
            #[cfg(unix)]
            {
                builder = builder.unix_socket(path.clone());
            }
            #[cfg(not(unix))]
            {
                return Err(Error::new(format!(
                    "this platform has no Unix sockets ({})",
                    path.display()
                )));
            }
        }
        if let Some(pem) = &settings.root_certificates {
            let certificates = reqwest::Certificate::from_pem_bundle(pem)
                .map_err(|err| Error::new("the root certificates are not PEM").with_source(err))?;
            if settings.only_root_certificates {
                builder = builder.tls_certs_only(certificates);
            } else {
                builder = builder.tls_certs_merge(certificates);
            }
        }
        if let Some(identity) = &settings.client_identity {
            let identity = reqwest::Identity::from_pem(&identity.0)
                .map_err(|err| Error::new("the client certificate and key are not PEM").with_source(err))?;
            builder = builder.identity(identity);
        }
        builder
            .build()
            .map_err(|err| Error::new("could not build the HTTP client").with_source(err))?
    }};
}

impl RestClient {
    pub const fn new() -> Self {
        Self {
            timeout: DEFAULT_TIMEOUT,
            guard: AddressGuard::Off,
            max_response_bytes: MAX_RESPONSE_BYTES,
            truncate_body: false,
            max_redirects: MAX_REDIRECTS,
            redirect_any_host: false,
            https_only: false,
            connect_timeout: CONNECT_TIMEOUT,
            unix_socket: None,
            no_proxy: false,
            root_certificates: None,
            only_root_certificates: false,
            client_identity: None,
            limits: outbound_limits::installed,
            slots: &outbound_limits::OPEN,
            transport: OnceLock::new(),
            abortable_transport: OnceLock::new(),
        }
    }

    /// Send every request over this Unix socket (a Docker or Podman API socket): the URL's host is not resolved, and
    /// its path and query are what the server sees. On a platform with no Unix sockets a send fails.
    #[must_use]
    pub fn unix_socket(mut self, path: impl Into<std::path::PathBuf>) -> Self {
        self.unix_socket = Some(path.into());
        self
    }

    /// Trust these certificates (PEM, one or more) beside the system's: a private authority's, as a Docker daemon's
    /// TLS has.
    #[must_use]
    pub fn root_certificates_pem(mut self, pem: impl Into<Vec<u8>>) -> Self {
        self.root_certificates = Some(pem.into());
        self
    }

    /// Trust only these certificates (PEM, one or more), in place of the system's: a private authority a setting names
    /// as the one to check a server against.
    #[must_use]
    pub fn only_root_certificates_pem(mut self, pem: impl Into<Vec<u8>>) -> Self {
        self.root_certificates = Some(pem.into());
        self.only_root_certificates = true;
        self
    }

    /// Present this client certificate: its PEM and its private key's PEM, in one buffer.
    #[must_use]
    pub fn client_identity_pem(mut self, pem: impl Into<Vec<u8>>) -> Self {
        self.client_identity = Some(ClientIdentity(pem.into()));
        self
    }

    /// How long a connection may take to open, 10 seconds by default.
    #[must_use]
    pub fn connect_timeout(mut self, timeout: Duration) -> Self {
        self.connect_timeout = timeout;
        // The timeout is part of the transport, so one built before this is not kept.
        self.transport = OnceLock::new();
        self.abortable_transport = OnceLock::new();
        self
    }

    /// Refuse a host that resolves to a loopback, private, link-local, shared (CGNAT), or unspecified address,
    /// including the cloud metadata address and those addresses inside IPv6. Use it for URLs a user or a remote
    /// system supplied. The framework's own calls to a local server leave it off.
    ///
    /// The check is in the client's resolver, so the addresses checked are the ones connected to: a name that
    /// resolves to a public address for the check and an internal one for the connect cannot get past it. A
    /// redirect is resolved the same way.
    ///
    /// A guarded client goes direct, never through a proxy named in the environment: the proxy would resolve the name
    /// and the check would see only the proxy's.
    #[must_use]
    pub fn deny_internal_addresses(mut self, deny: bool) -> Self {
        if deny {
            self.guard = AddressGuard::Internal;
        } else if self.guard == AddressGuard::Internal {
            self.guard = AddressGuard::Off;
        }
        // The resolver is part of the transport, so one built before this is not kept.
        self.transport = OnceLock::new();
        self.abortable_transport = OnceLock::new();
        self
    }

    /// [`deny_internal_addresses`](Self::deny_internal_addresses) with no regard to the deployer's list of hosts: for a
    /// request that goes where a mail does (a domain's MTA-STS policy), which the list does not hold either.
    #[must_use]
    pub fn public_addresses(self) -> Self {
        let mut client = self.deny_internal_addresses(true);
        client.guard = AddressGuard::Public;
        client
    }

    /// The guard of an address that a user or a stored row gives: [`deny_internal_addresses`](Self::deny_internal_addresses),
    /// or with `allowed` (the row's `allowPrivateNetwork`, a `...-private-network` setting) an internal address too,
    /// but no link-local or metadata one and, as under the full guard, no host off the deployer's list.
    #[must_use]
    pub fn private_network(self, allowed: bool) -> Self {
        let mut client = self.deny_internal_addresses(!allowed);
        if allowed {
            client.guard = AddressGuard::Private;
        }
        client
    }

    /// Refuse every request whose URL is not https, before anything is sent: a client that carries a credential with
    /// each request (a provider's API key) never sends it in clear text, whatever URL a caller builds. A redirect never
    /// goes from https to http on any client.
    #[must_use]
    pub fn https_only(mut self, on: bool) -> Self {
        self.https_only = on;
        self
    }

    /// Refuse only link-local and cloud metadata addresses (`moqui_lib::net::link_local_address`), checked as
    /// [`deny_internal_addresses`](Self::deny_internal_addresses) checks: for a request that may go to the private
    /// network, such as a monitoring scrape of an exporter beside the server. A name's link-local addresses are left out
    /// and the rest connected to, so a `.local` name (which has `fe80::` ones on macOS) still works.
    /// `deny_internal_addresses(true)` refuses these too. Unlike that guard this one keeps a proxy named in the
    /// environment, which then resolves the name.
    #[must_use]
    pub fn deny_link_local_addresses(mut self, deny: bool) -> Self {
        if deny && self.guard == AddressGuard::Off {
            self.guard = AddressGuard::LinkLocal;
        } else if !deny && self.guard == AddressGuard::LinkLocal {
            self.guard = AddressGuard::Off;
        }
        // The resolver is part of the transport, so one built before this is not kept.
        self.transport = OnceLock::new();
        self.abortable_transport = OnceLock::new();
        self
    }

    /// Connect only to an address of this organization's own network ([`crate::net::inside_address`]), checked as
    /// [`deny_internal_addresses`](Self::deny_internal_addresses) checks and through no proxy: for a request whose words may not
    /// leave it. It replaces another address guard.
    #[must_use]
    pub fn only_inside_addresses(mut self) -> Self {
        self.guard = AddressGuard::Inside;
        self.transport = OnceLock::new();
        self.abortable_transport = OnceLock::new();
        self
    }

    /// Use no proxy named in the environment (`HTTP_PROXY` and the rest): for a request whose URL holds a secret that a
    /// proxy must not see, such as a plain-http call to a host on the private network. `deny_internal_addresses(true)`
    /// does this already.
    #[must_use]
    pub fn no_proxy(mut self, no_proxy: bool) -> Self {
        self.no_proxy = no_proxy;
        self.transport = OnceLock::new();
        self.abortable_transport = OnceLock::new();
        self
    }

    /// The largest response body read, 16 MB by default. A larger body is an error, unless [`truncate_body`]
    /// keeps its first bytes.
    ///
    /// [`truncate_body`]: Self::truncate_body
    #[must_use]
    pub fn max_response_bytes(mut self, max: u64) -> Self {
        self.max_response_bytes = max;
        self
    }

    /// Keep the first [`max_response_bytes`](Self::max_response_bytes) of a larger body instead of failing: for a
    /// caller that reads only the start of a page, such as its head.
    #[must_use]
    pub fn truncate_body(mut self, truncate: bool) -> Self {
        self.truncate_body = truncate;
        self
    }

    /// Follow at most `max` redirects (5 by default), to the same host only, or with `any_host` to any host. Never
    /// from https to http. With [`deny_internal_addresses`](Self::deny_internal_addresses) each hop is checked: a
    /// name by the resolver, an internal address written out ([`internal_literal`]) here.
    #[must_use]
    pub fn redirects(mut self, max: usize, any_host: bool) -> Self {
        self.max_redirects = max;
        self.redirect_any_host = any_host;
        // The redirect policy is part of the transport, so one built before this is not kept.
        self.transport = OnceLock::new();
        self.abortable_transport = OnceLock::new();
        self
    }

    /// Full-response timeout. The default is 30 seconds.
    #[must_use]
    pub fn timeout(mut self, timeout: Duration) -> Self {
        self.timeout = timeout;
        self
    }

    pub fn get(&self, url: impl Into<String>) -> Call<'_> {
        self.call(Method::Get, url)
    }

    pub fn post(&self, url: impl Into<String>) -> Call<'_> {
        self.call(Method::Post, url)
    }

    pub fn put(&self, url: impl Into<String>) -> Call<'_> {
        self.call(Method::Put, url)
    }

    pub fn patch(&self, url: impl Into<String>) -> Call<'_> {
        self.call(Method::Patch, url)
    }

    pub fn delete(&self, url: impl Into<String>) -> Call<'_> {
        self.call(Method::Delete, url)
    }

    /// A call with a method chosen at run time.
    pub fn request(&self, method: Method, url: impl Into<String>) -> Call<'_> {
        self.call(method, url)
    }

    /// Send a request that already passed [`sim_allows_http`].
    pub fn execute(&self, request: PreparedRequest) -> Result<RestResponse, Error> {
        let client = self.transport()?;
        let method = request.method;
        let url = request.url;
        let shown = redacted(&url);
        // An address in the URL is not resolved, so the resolver does not see it.
        deny_literal(self.guard, &url)?;
        let _slot = self.admit(&url, &request.headers, || false)?;
        let mut builder = client.request(method.as_reqwest(), &url);
        for (name, value) in sent_headers(&request.headers) {
            builder = builder.header(name.as_str(), value.as_str());
        }
        if let Some(body) = request.body {
            builder = builder.body(body);
        }
        let response = builder
            .timeout(request.timeout)
            .send()
            .map_err(|err| Error::new(format!("HTTP {method} {shown} failed")).with_source(err.without_url()))?;
        let status = response.status().as_u16();
        let headers: Vec<(String, String)> = response
            .headers()
            .iter()
            .filter_map(|(name, value)| Some((name.as_str().to_string(), value.to_str().ok()?.to_string())))
            .collect();
        let max = request
            .max_response_bytes
            .map_or(self.max_response_bytes, |own| own.min(self.max_response_bytes));
        if !self.truncate_body && response.content_length().is_some_and(|length| length > max) {
            return Err(Error::new(format!(
                "HTTP {method} {shown} response is larger than the limit"
            )));
        }
        let mut bytes = Vec::new();
        std::io::Read::read_to_end(&mut std::io::Read::take(response, max.saturating_add(1)), &mut bytes)
            .map_err(|err| Error::new(format!("HTTP {method} {shown} response body failed")).with_source(err))?;
        if u64::try_from(bytes.len()).unwrap_or(u64::MAX) > max {
            if !self.truncate_body {
                return Err(Error::new(format!(
                    "HTTP {method} {shown} response is larger than the limit"
                )));
            }
            bytes.truncate(usize::try_from(max).unwrap_or(usize::MAX));
        }
        let body = String::from_utf8_lossy(&bytes).into_owned();
        Ok(RestResponse {
            status,
            body,
            bytes,
            headers,
        })
    }

    /// Send a request with a body of bytes and return as soon as the response headers are in: the body is a reader the
    /// caller drains, for a proxy that passes a large body on without holding it. `timeout` covers the whole exchange,
    /// the body's read included. The response size limit does not apply; the caller bounds what it reads.
    ///
    /// # Errors
    ///
    /// Returns an error when the URL or a header is not valid or the request fails before the response headers.
    pub fn open(&self, request: OpenRequest) -> Result<OpenResponse, Error> {
        self.check_url(&request.url)?;
        for (name, value) in &request.headers {
            check_header(name, value)?;
        }
        deny_literal(self.guard, &request.url)?;
        let client = self.transport()?;
        let slot = self.admit(&request.url, &request.headers, || false)?;
        let method = request.method;
        let shown = redacted(&request.url);
        let mut builder = client.request(method.as_reqwest(), &request.url);
        for (name, value) in sent_headers(&request.headers) {
            builder = builder.header(name.as_str(), value.as_str());
        }
        if let Some(body) = request.body {
            builder = builder.body(body);
        }
        let response = builder
            .timeout(request.timeout.unwrap_or(self.timeout))
            .send()
            .map_err(|err| Error::new(format!("HTTP {method} {shown} failed")).with_source(err.without_url()))?;
        let status = response.status().as_u16();
        let headers = response
            .headers()
            .iter()
            .filter_map(|(name, value)| Some((name.as_str().to_string(), value.to_str().ok()?.to_string())))
            .collect();
        Ok(OpenResponse {
            status,
            headers,
            length: response.content_length(),
            reader: held(response, slot),
        })
    }

    /// [`Self::open`], stopped by `abort`: the request and each read of the body are checked against it every 100 ms,
    /// and once it is set the request is dropped, which closes its connection (a model server then stops working on
    /// it), and the open or the read fails. The request runs on the async client, on a runtime of this module's own, so
    /// the caller's thread only waits.
    ///
    /// # Errors
    ///
    /// As [`Self::open`], and when `abort` was set before the response headers.
    pub fn open_abortable(&self, request: OpenRequest, abort: &Abort) -> Result<OpenResponse, Error> {
        self.check_url(&request.url)?;
        for (name, value) in &request.headers {
            check_header(name, value)?;
        }
        deny_literal(self.guard, &request.url)?;
        let runtime = abortable_runtime()?;
        let client = self.abortable_transport(runtime)?;
        let slot = self.admit(&request.url, &request.headers, || abort.is_aborted())?;
        let method = request.method;
        let shown = redacted(&request.url);
        let mut builder = client.request(method.as_reqwest(), &request.url);
        for (name, value) in sent_headers(&request.headers) {
            builder = builder.header(name.as_str(), value.as_str());
        }
        if let Some(body) = request.body {
            builder = builder.body(body);
        }
        let builder = builder.timeout(request.timeout.unwrap_or(self.timeout));
        // sent inside the task: reqwest starts the request's timer as it sends, which needs the runtime
        let sent = async move { builder.send().await };
        let response = match wait_abortable(runtime, sent, abort) {
            Ok(sent) => {
                sent.map_err(|err| Error::new(format!("HTTP {method} {shown} failed")).with_source(err.without_url()))?
            }
            Err(Stopped::Aborted) => return Err(Error::new(format!("HTTP {method} {shown} was aborted"))),
            Err(Stopped::Lost) => {
                return Err(Error::new(format!(
                    "HTTP {method} {shown} failed: its task ended without an answer"
                )))
            }
        };
        let status = response.status().as_u16();
        let headers = response
            .headers()
            .iter()
            .filter_map(|(name, value)| Some((name.as_str().to_string(), value.to_str().ok()?.to_string())))
            .collect();
        let length = response.content_length();
        Ok(OpenResponse {
            status,
            headers,
            length,
            reader: held(
                AbortableBody {
                    response: Some(response),
                    chunk: bytes::Bytes::new(),
                    abort: abort.clone(),
                    runtime: runtime.clone(),
                },
                slot,
            ),
        })
    }

    /// [`Self::open`] with a request body read from `body` as it is sent (a file, an archive being written), so a
    /// large upload is not held in memory. `length` is its size when known; without it the body is sent chunked.
    ///
    /// # Errors
    ///
    /// As [`Self::open`]; `request.body` must be `None`.
    pub fn upload(
        &self,
        request: OpenRequest,
        body: Box<dyn std::io::Read + Send>,
        length: Option<u64>,
    ) -> Result<OpenResponse, Error> {
        if request.body.is_some() {
            return Err(Error::new("an upload takes its body from the reader, not the request"));
        }
        self.check_url(&request.url)?;
        for (name, value) in &request.headers {
            check_header(name, value)?;
        }
        deny_literal(self.guard, &request.url)?;
        let client = self.transport()?;
        let slot = self.admit(&request.url, &request.headers, || false)?;
        let method = request.method;
        let shown = redacted(&request.url);
        let mut builder = client.request(method.as_reqwest(), &request.url);
        for (name, value) in sent_headers(&request.headers) {
            builder = builder.header(name.as_str(), value.as_str());
        }
        let body = match length {
            Some(length) => reqwest::blocking::Body::sized(body, length),
            None => reqwest::blocking::Body::new(body),
        };
        let response = builder
            .body(body)
            .timeout(request.timeout.unwrap_or(self.timeout))
            .send()
            .map_err(|err| Error::new(format!("HTTP {method} {shown} failed")).with_source(err.without_url()))?;
        let status = response.status().as_u16();
        let headers = response
            .headers()
            .iter()
            .filter_map(|(name, value)| Some((name.as_str().to_string(), value.to_str().ok()?.to_string())))
            .collect();
        Ok(OpenResponse {
            status,
            headers,
            length: response.content_length(),
            reader: held(response, slot),
        })
    }

    /// The URL a request may go to, whichever way it is sent: http or https, and https alone on an
    /// [`https_only`](Self::https_only) client.
    fn check_url(&self, url: &str) -> Result<(), Error> {
        let parsed = reqwest::Url::parse(url)
            .map_err(|err| Error::new(format!("invalid URL {}", redacted(url))).with_source(err))?;
        if !matches!(parsed.scheme(), "http" | "https") {
            return Err(Error::new(format!("URL {} must be http or https", redacted(url))));
        }
        if self.https_only && parsed.scheme() != "https" {
            return Err(Error::new(format!(
                "URL {} is not https, and this client sends over https only",
                redacted(url)
            )));
        }
        Ok(())
    }

    /// What a request passes before anything is connected for it: the limits on its size, then a place among the requests
    /// open at once, waited for as long as a connection would be, unless `stopped`.
    fn admit(&self, url: &str, headers: &[(String, String)], stopped: impl Fn() -> bool) -> Result<Slot, Error> {
        let limits = (self.limits)();
        let shown = redacted(url);
        let bytes = headers.iter().map(|(name, value)| name.len() + value.len()).sum();
        limits.check_size(url, bytes, &shown)?;
        self.slots
            .take(limits.max_connections, self.connect_timeout, stopped)
            .map_err(|err| Error::new(format!("HTTP request to {shown} not sent")).with_source(err))
    }

    fn call(&self, method: Method, url: impl Into<String>) -> Call<'_> {
        Call {
            client: self,
            method,
            url: url.into(),
            headers: Vec::new(),
            body: PendingBody::Absent,
            timeout: self.timeout,
            allow_in_sim: false,
            max_response_bytes: None,
        }
    }

    fn transport(&self) -> Result<&reqwest::blocking::Client, Error> {
        if let Some(client) = self.transport.get() {
            return Ok(client);
        }
        let built = configured!(self, reqwest::blocking::Client::builder());
        Ok(self.transport.get_or_init(|| built))
    }

    /// The async client of [`open_abortable`](Self::open_abortable): the settings of [`transport`](Self::transport),
    /// built in the abortable runtime.
    fn abortable_transport(&self, runtime: &tokio::runtime::Handle) -> Result<&reqwest::Client, Error> {
        if let Some(client) = self.abortable_transport.get() {
            return Ok(client);
        }
        let _entered = runtime.enter();
        let built = configured!(self, reqwest::Client::builder());
        Ok(self.abortable_transport.get_or_init(|| built))
    }
}

#[derive(Debug)]
enum PendingBody {
    Absent,
    Json(String),
    Text(String),
    Invalid(Error),
}

/// One call on a [`RestClient`]. `allow_in_sim` defaults to false.
#[derive(Debug)]
#[must_use = "call prepare or send to use this HTTP call"]
pub struct Call<'a> {
    client: &'a RestClient,
    method: Method,
    url: String,
    headers: Vec<(String, String)>,
    body: PendingBody,
    timeout: Duration,
    allow_in_sim: bool,
    max_response_bytes: Option<u64>,
}

impl Call<'_> {
    pub fn header(mut self, name: impl Into<String>, value: impl Into<String>) -> Self {
        self.headers.push((name.into(), value.into()));
        self
    }

    /// JSON body. Sets `content-type: application/json` unless one is already set.
    pub fn json<T: Serialize + ?Sized>(mut self, value: &T) -> Self {
        self.body = match serde_json::to_string(value) {
            Ok(text) => PendingBody::Json(text),
            Err(err) => PendingBody::Invalid(Error::new("could not encode the JSON body").with_source(err)),
        };
        self
    }

    /// A text body sent as given, such as newline-delimited JSON. Sets `content-type` unless one is
    /// already set.
    pub fn text(mut self, content_type: &str, body: impl Into<String>) -> Self {
        if !has_content_type(&self.headers) {
            self.headers
                .push(("content-type".to_string(), content_type.to_string()));
        }
        self.body = PendingBody::Text(body.into());
        self
    }

    pub fn timeout(mut self, timeout: Duration) -> Self {
        self.timeout = timeout;
        self
    }

    /// The largest response body this call reads, when below the client's
    /// [`max_response_bytes`](RestClient::max_response_bytes): a larger body is an error (or cut, with the client's
    /// [`truncate_body`](RestClient::truncate_body)), read no further than that.
    pub fn max_response_bytes(mut self, max: u64) -> Self {
        self.max_response_bytes = Some(max);
        self
    }

    /// Allow this call when `sim` is true. Defaults to false.
    pub fn allow_in_sim(mut self, allow_in_sim: bool) -> Self {
        self.allow_in_sim = allow_in_sim;
        self
    }

    /// Build the request when the sim predicate allows it.
    ///
    /// A denial returns before [`PreparedRequest`] is constructed.
    pub fn prepare(self, sim: bool) -> Result<PreparedRequest, Error> {
        if !sim_allows_http(sim, self.allow_in_sim) {
            return Err(Error::new(format!(
                "HTTP {} {} denied because sim mode is active",
                self.method,
                redacted(&self.url)
            )));
        }
        self.into_prepared()
    }

    /// [`prepare`](Self::prepare), then send with blocking reqwest.
    pub fn send(self, sim: bool) -> Result<RestResponse, Error> {
        let client = self.client;
        let request = self.prepare(sim)?;
        client.execute(request)
    }

    fn into_prepared(self) -> Result<PreparedRequest, Error> {
        self.client.check_url(&self.url)?;
        for (name, value) in &self.headers {
            check_header(name, value)?;
        }
        let mut headers = self.headers;
        let body = match self.body {
            PendingBody::Absent => None,
            PendingBody::Invalid(err) => return Err(err),
            PendingBody::Json(text) => {
                if !has_content_type(&headers) {
                    headers.push(("content-type".to_string(), "application/json".to_string()));
                }
                Some(text)
            }
            PendingBody::Text(text) => Some(text),
        };
        Ok(PreparedRequest {
            method: self.method,
            url: self.url,
            headers,
            body,
            timeout: self.timeout,
            max_response_bytes: self.max_response_bytes,
        })
    }
}

/// The response to [`send_limited`], with its request's place among those open at once, given back when this is dropped:
/// read the body before.
#[derive(Debug)]
pub struct LimitedResponse {
    pub response: reqwest::Response,
    _slot: Slot,
}

/// Why [`send_limited`] sent nothing or got no answer.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum SendFailure {
    /// A limit of this server's own ([`crate::outbound_limits`]), before anything was sent: not the other side's doing.
    Limit(String),
    /// Anything else.
    Failed(String),
}

impl fmt::Display for SendFailure {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        let (Self::Limit(why) | Self::Failed(why)) = self;
        f.write_str(why)
    }
}

impl From<String> for SendFailure {
    fn from(why: String) -> Self {
        Self::Failed(why)
    }
}

impl From<SendFailure> for String {
    fn from(failure: SendFailure) -> Self {
        failure.to_string()
    }
}

/// Send `request` of an async client that is not a [`RestClient`] (a single sign-on provider's library, a printer, the spam
/// filter) under what holds for every request of a `RestClient`: the limits on its size, its place among the requests open
/// at once, waited for as long as a connection may take, and no framing header of the caller's. A server's own code sends
/// no request of a `reqwest` client in another way (`every_http_client_is_the_rest_client_or_one_named_here`).
///
/// # Errors
///
/// Why it was not sent, a limit of ours apart; the resolver's refusal of an address ([`guard_refusal`]) before reqwest's
/// own text.
pub async fn send_limited(request: reqwest::RequestBuilder) -> Result<LimitedResponse, SendFailure> {
    send_under(
        request,
        outbound_limits::installed(),
        &outbound_limits::OPEN,
        CONNECT_TIMEOUT,
    )
    .await
}

async fn send_under(
    request: reqwest::RequestBuilder,
    limits: Limits,
    slots: &'static Slots,
    wait: Duration,
) -> Result<LimitedResponse, SendFailure> {
    let (client, request) = request.build_split();
    let mut request = request.map_err(|err| err.to_string())?;
    request.headers_mut().remove(reqwest::header::CONTENT_LENGTH);
    request.headers_mut().remove(reqwest::header::TRANSFER_ENCODING);
    let headers = request.headers().iter();
    let bytes = headers.map(|(name, value)| name.as_str().len() + value.len()).sum();
    let url = request.url().as_str();
    limits
        .check_size(url, bytes, &redacted(url))
        .map_err(|err| SendFailure::Limit(err.message().to_string()))?;
    let until = std::time::Instant::now() + wait;
    let slot = loop {
        if let Some(slot) = slots.try_take(limits.max_connections) {
            break slot;
        }
        if std::time::Instant::now() >= until {
            let full = Slots::full(limits.max_connections);
            return Err(SendFailure::Limit(full.message().to_string()));
        }
        tokio::time::sleep(ABORT_CHECK).await;
    };
    let sent = client.execute(request).await;
    let response = sent.map_err(|err| guard_refusal(&err).unwrap_or_else(|| err.to_string()))?;
    Ok(LimitedResponse { response, _slot: slot })
}

/// `body` with its request's place among those open, given back when the caller is done with it.
fn held(body: impl std::io::Read + Send + 'static, slot: Slot) -> Box<dyn std::io::Read + Send> {
    Box::new(HeldBody {
        body: Box::new(body),
        _slot: slot,
    })
}

/// Follow up to `max` redirects over the same or a safer scheme, and only to the same host unless `any_host`. A
/// redirect anywhere else comes back as the 3xx response, so a header meant for one server never goes to another.
/// With a guard a hop to an address it refuses, written out, is an error; the resolver checks a name.
fn redirect_policy(max: usize, any_host: bool, guard: AddressGuard) -> reqwest::redirect::Policy {
    reqwest::redirect::Policy::custom(move |attempt| {
        if attempt.previous().len() >= max {
            return attempt.stop();
        }
        let next = attempt.url();
        if let Err(err) = guard.check_literal(next) {
            return attempt.error(err.message().to_string());
        }
        let origin = attempt.previous().first().cloned();
        let same_host = any_host
            || origin.as_ref().is_some_and(|first| {
                first.host_str() == next.host_str() && first.port_or_known_default() == next.port_or_known_default()
            });
        let downgrade = origin
            .as_ref()
            .is_some_and(|first| first.scheme() == "https" && next.scheme() != "https");
        if same_host && !downgrade && matches!(next.scheme(), "http" | "https") {
            attempt.follow()
        } else {
            attempt.stop()
        }
    })
}

/// `scheme://host/path` with no user, password, or query, for messages and logs.
/// Whether a request's error is one its receiver never got: the connection could not be made (or the request could not
/// be built), so sending it again cannot do its work twice. A timeout or a connection lost after the request went out is
/// not: the receiver may have acted on it.
pub fn never_sent(error: &Error) -> bool {
    let mut source: Option<&(dyn std::error::Error + 'static)> = std::error::Error::source(error);
    while let Some(cause) = source {
        if let Some(http) = cause.downcast_ref::<reqwest::Error>() {
            return http.is_connect() || http.is_builder();
        }
        source = cause.source();
    }
    false
}

pub fn redacted(url: &str) -> String {
    match reqwest::Url::parse(url) {
        Ok(parsed) => {
            let host = parsed.host_str().unwrap_or("");
            let port = parsed.port().map(|port| format!(":{port}")).unwrap_or_default();
            format!("{}://{host}{port}{}", parsed.scheme(), parsed.path())
        }
        Err(_) => "(invalid URL)".to_string(),
    }
}

/// Which addresses a client refuses: none, link-local and metadata only (also with the hosts off the deployer's list,
/// for an address a row that allows the private network gives), every internal one, with those hosts or without, or all
/// but those of the own network.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum AddressGuard {
    Off,
    LinkLocal,
    Private,
    Internal,
    Public,
    Inside,
}

impl AddressGuard {
    /// Refuse a URL whose host is an address this guard refuses, written out, and, but for the conf's own addresses
    /// (`LinkLocal`) and a mail's (`Public`), one that is not on the deployer's list
    /// ([`crate::net::outbound_refusal`]). A name's addresses are left to the resolver.
    fn check_literal(self, url: &reqwest::Url) -> Result<(), Error> {
        let (refused, what) = match self {
            Self::Off => return Ok(()),
            Self::LinkLocal | Self::Private => {
                (link_local_literal(url), "a link-local address and is not allowed here")
            }
            Self::Internal | Self::Public => (internal_literal(url), "an internal address and is not allowed here"),
            Self::Inside => (
                host_ip(url).is_some_and(|address| !crate::net::inside_address(address)),
                crate::net::NOT_INSIDE,
            ),
        };
        if refused {
            return Err(Error::new(format!("{} is {what}", redacted(url.as_str()))));
        }
        match self {
            Self::Internal | Self::Private => outbound_refusal(url).map_or(Ok(()), |refusal| Err(Error::new(refusal))),
            _ => Ok(()),
        }
    }
}

/// [`crate::net::outbound_refusal`] of `url`, for a client built outside [`RestClient`] with the [`PublicOnly`]
/// resolver, which asks it before each request.
pub fn outbound_refusal(url: &reqwest::Url) -> Option<String> {
    let host = url.host_str().unwrap_or_default();
    crate::net::outbound_refusal(
        host,
        url.port_or_known_default().unwrap_or_default(),
        Some(url.as_str()),
    )
}

/// Refuse a URL whose host is an address `guard` refuses, written out; with a guard, also one with no host.
fn deny_literal(guard: AddressGuard, url: &str) -> Result<(), Error> {
    if guard == AddressGuard::Off {
        return Ok(());
    }
    let parsed = reqwest::Url::parse(url)
        .map_err(|err| Error::new(format!("invalid URL {}", redacted(url))).with_source(err))?;
    if parsed.host_str().is_none() {
        return Err(Error::new(format!("URL {} has no host", redacted(url))));
    }
    guard.check_literal(&parsed)
}

fn host_ip(url: &reqwest::Url) -> Option<std::net::IpAddr> {
    url.host_str()?
        .trim_start_matches('[')
        .trim_end_matches(']')
        .parse()
        .ok()
}

/// The IP address written as the host of `url`, read as the URL parser reads it (`http://2852039166/` and
/// `http://0xa9.254.169.254/` are 169.254.169.254), or `None` for a name or a URL that does not parse. No lookup.
pub fn host_address(url: &str) -> Option<std::net::IpAddr> {
    let parsed = reqwest::Url::parse(url).ok()?;
    parsed
        .host_str()?
        .trim_start_matches('[')
        .trim_end_matches(']')
        .parse()
        .ok()
}

/// The host of `url` as the URL parser reads it (no brackets on an IPv6 address) and its port, or the scheme's
/// default; `None` for a URL that does not parse or has no host. No lookup.
pub fn host_and_port(url: &str) -> Option<(String, u16)> {
    let parsed = reqwest::Url::parse(url).ok()?;
    let host = parsed.host_str().filter(|host| !host.is_empty())?;
    let port = parsed.port_or_known_default()?;
    Some((host.trim_start_matches('[').trim_end_matches(']').to_string(), port))
}

/// Whether `url` is at or under the base URL `base`, as the URL parser reads both: the same scheme, host and port (the
/// scheme's default when none is written), no user or password in `url`, and its path the base's path or below it
/// (`/a` holds `/a` and `/a/b`, not `/ab`; dot segments are resolved first). The base's query and fragment are not
/// read. So `https://pass.example.com.evil/` and `https://pass.example.com@evil/` are not under
/// `https://pass.example.com`. False when either does not parse, has no host, or is not http or https.
pub fn url_under_base(url: &str, base: &str) -> bool {
    let (Ok(url), Ok(base)) = (reqwest::Url::parse(url.trim()), reqwest::Url::parse(base.trim())) else {
        return false;
    };
    let web = |parsed: &reqwest::Url| matches!(parsed.scheme(), "http" | "https") && parsed.host_str().is_some();
    if !web(&url) || !web(&base) || !url.username().is_empty() || url.password().is_some() {
        return false;
    }
    if url.scheme() != base.scheme()
        || url.host_str() != base.host_str()
        || url.port_or_known_default() != base.port_or_known_default()
    {
        return false;
    }
    let base_path = base.path().trim_end_matches('/');
    let path = url.path();
    base_path.is_empty() || path == base_path || path.strip_prefix(base_path).is_some_and(|rest| rest.starts_with('/'))
}

/// Whether the host of `url` is an internal IP address written out (a name is not: only a lookup tells). The URL
/// parser has already put an IPv4 host in dotted form, however it was written.
pub fn internal_literal(url: &reqwest::Url) -> bool {
    host_ip(url).is_some_and(internal_address)
}

/// Whether the host of `url` is a link-local or cloud metadata address written out ([`crate::net::link_local_address`]),
/// for a client with the [`NotLinkLocal`] resolver, as [`internal_literal`] is for [`PublicOnly`].
pub fn link_local_literal(url: &reqwest::Url) -> bool {
    host_ip(url).is_some_and(crate::net::link_local_address)
}

/// Whether the host of `url` is a cloud metadata address written out ([`crate::net::metadata_address`]), for a client
/// with the [`NotMetadata`] resolver.
pub fn metadata_literal(url: &reqwest::Url) -> bool {
    host_ip(url).is_some_and(crate::net::metadata_address)
}

/// The refusal of a [`PublicOnly`], [`NotLinkLocal`], [`NotMetadata`] or [`InsideOnly`] resolver in the causes of a request's error (`10.0.0.1 is an
/// internal address and is not allowed here`), which reqwest's own text leaves out; none for another failure.
pub fn guard_refusal(error: &(dyn std::error::Error + 'static)) -> Option<String> {
    let mut source = Some(error);
    while let Some(cause) = source {
        let text = cause.to_string();
        if [
            "is an internal address",
            "is a link-local address",
            "is a cloud metadata address",
            crate::net::NOT_INSIDE,
        ]
        .iter()
        .any(|refusal| text.contains(refusal))
        {
            return Some(text);
        }
        source = cause.source();
    }
    None
}

/// How often an abortable open checks its abort.
const ABORT_CHECK: Duration = Duration::from_millis(100);

/// The runtime of the abortable opens: one current-thread runtime, driven by a thread of its own, on which each request
/// and each read of a body is a task, so a waiting caller can drop it.
fn abortable_runtime() -> Result<&'static tokio::runtime::Handle, Error> {
    static RUNTIME: OnceLock<Result<tokio::runtime::Handle, String>> = OnceLock::new();
    RUNTIME
        .get_or_init(|| {
            let runtime = tokio::runtime::Builder::new_current_thread()
                .enable_all()
                .build()
                .map_err(|err| err.to_string())?;
            let handle = runtime.handle().clone();
            std::thread::Builder::new()
                .name("moqui-http-abortable".to_string())
                .spawn(move || runtime.block_on(std::future::pending::<()>()))
                .map_err(|err| err.to_string())?;
            Ok(handle)
        })
        .as_ref()
        .map_err(|err| Error::new(format!("the HTTP runtime did not start: {err}")))
}

/// Why [`wait_abortable`] gave no answer.
enum Stopped {
    /// The abort was set; the task is dropped.
    Aborted,
    /// The task ended without an answer (it panicked, or the runtime is gone).
    Lost,
}

/// Run `future` as a task on `runtime` and wait for its answer on this thread, [`ABORT_CHECK`] at a time, dropping the
/// task once `abort` is set.
fn wait_abortable<T: Send + 'static>(
    runtime: &tokio::runtime::Handle,
    future: impl std::future::Future<Output = T> + Send + 'static,
    abort: &Abort,
) -> Result<T, Stopped> {
    if abort.is_aborted() {
        return Err(Stopped::Aborted);
    }
    let (sender, receiver) = std::sync::mpsc::channel();
    let task = runtime.spawn(async move {
        let _ = sender.send(future.await);
    });
    loop {
        match receiver.recv_timeout(ABORT_CHECK) {
            Ok(answer) => return Ok(answer),
            Err(std::sync::mpsc::RecvTimeoutError::Disconnected) => return Err(Stopped::Lost),
            Err(std::sync::mpsc::RecvTimeoutError::Timeout) => {
                if abort.is_aborted() {
                    task.abort();
                    return Err(Stopped::Aborted);
                }
            }
        }
    }
}

/// The body of an [`RestClient::open_abortable`] response: each chunk is read as a task, waited for as the request was.
/// Dropping it, or an abort, drops the response and so closes its connection.
struct AbortableBody {
    response: Option<reqwest::Response>,
    /// What is left of the last chunk.
    chunk: bytes::Bytes,
    abort: Abort,
    runtime: tokio::runtime::Handle,
}

impl std::io::Read for AbortableBody {
    fn read(&mut self, buffer: &mut [u8]) -> std::io::Result<usize> {
        if buffer.is_empty() {
            return Ok(0);
        }
        while self.chunk.is_empty() {
            let Some(mut response) = self.response.take() else {
                return Ok(0);
            };
            let next = async move {
                let next = response.chunk().await;
                (response, next)
            };
            match wait_abortable(&self.runtime, next, &self.abort) {
                Ok((response, Ok(Some(chunk)))) => {
                    self.chunk = chunk;
                    self.response = Some(response);
                }
                Ok((_, Ok(None))) => return Ok(0),
                Ok((_, Err(err))) => return Err(std::io::Error::other(err.without_url())),
                Err(Stopped::Aborted) => return Err(std::io::Error::other("the response body was aborted")),
                Err(Stopped::Lost) => {
                    return Err(std::io::Error::other(
                        "the response body's task ended without an answer",
                    ))
                }
            }
        }
        let count = buffer.len().min(self.chunk.len());
        buffer[..count].copy_from_slice(&self.chunk.split_to(count));
        Ok(count)
    }
}

/// The resolver of a client that denies internal addresses: the system lookup, failing when any address is
/// internal. The lookup runs on its own thread, as reqwest's own resolver does, so it does not hold up the client's
/// runtime. Public for a client built outside [`RestClient`] (the SSO and IPP clients, MTA-STS); such a client checks
/// an address written out itself ([`internal_literal`]), which no resolver sees, follows no redirect (a hop's address
/// written out would pass), and calls `no_proxy()`, since a proxy resolves the name itself.
#[derive(Debug, Clone, Copy, Default)]
pub struct PublicOnly;

impl reqwest::dns::Resolve for PublicOnly {
    fn resolve(&self, name: reqwest::dns::Name) -> reqwest::dns::Resolving {
        let host = name.as_str().to_string();
        Box::pin(Lookup::start(host, crate::net::public_addresses))
    }
}

/// The resolver of a client that refuses only link-local and metadata addresses, as [`PublicOnly`] refuses every
/// internal one: the guard of an endpoint an administrator configures, which may be on this machine or the private
/// network. A name's link-local addresses are left out and the rest connected to
/// ([`crate::net::non_link_local_addresses`]). Public for a client built outside [`RestClient`] (Rspamd's, the SSO
/// client allowed the private network, the load runner's); such a client checks an address written out itself
/// ([`link_local_literal`]), follows no redirect, and calls `no_proxy()`, since a proxy resolves the name itself.
#[derive(Debug, Clone, Copy, Default)]
pub struct NotLinkLocal;

impl reqwest::dns::Resolve for NotLinkLocal {
    fn resolve(&self, name: reqwest::dns::Name) -> reqwest::dns::Resolving {
        let host = name.as_str().to_string();
        Box::pin(Lookup::start(host, crate::net::non_link_local_addresses))
    }
}

/// The resolver of a client for a device on the LAN (a printer allowed the private network), which may have a
/// self-assigned link-local address: only the cloud metadata addresses are left out
/// ([`crate::net::non_metadata_addresses`]). Such a client checks an address written out itself
/// ([`metadata_literal`]), follows no redirect and calls `no_proxy()`.
#[derive(Debug, Clone, Copy, Default)]
pub struct NotMetadata;

impl reqwest::dns::Resolve for NotMetadata {
    fn resolve(&self, name: reqwest::dns::Name) -> reqwest::dns::Resolving {
        let host = name.as_str().to_string();
        Box::pin(Lookup::start(host, crate::net::non_metadata_addresses))
    }
}

/// The resolver of a client that connects only inside this organization's own network
/// ([`RestClient::only_inside_addresses`]), whatever a name answered before.
#[derive(Debug, Clone, Copy, Default)]
struct InsideOnly;

impl reqwest::dns::Resolve for InsideOnly {
    fn resolve(&self, name: reqwest::dns::Name) -> reqwest::dns::Resolving {
        let host = name.as_str().to_string();
        Box::pin(Lookup::start(host, crate::net::inside_addresses))
    }
}

/// A lookup that checks the addresses it finds: [`crate::net::public_addresses`], [`crate::net::non_link_local_addresses`],
/// [`crate::net::non_metadata_addresses`] or [`crate::net::inside_addresses`].
type CheckedLookup = fn(&str, u16) -> Result<Vec<std::net::SocketAddr>, Box<dyn std::error::Error + Send + Sync>>;

type LookupResult = Result<reqwest::dns::Addrs, Box<dyn std::error::Error + Send + Sync>>;

/// One lookup on a thread of its own, woken when the thread is done.
struct Lookup {
    shared: std::sync::Arc<std::sync::Mutex<LookupState>>,
}

#[derive(Default)]
struct LookupState {
    result: Option<LookupResult>,
    waker: Option<std::task::Waker>,
}

impl Lookup {
    fn start(host: String, lookup: CheckedLookup) -> Self {
        let shared = std::sync::Arc::new(std::sync::Mutex::new(LookupState::default()));
        let filled = std::sync::Arc::clone(&shared);
        let finish = move |result: LookupResult| {
            let mut state = lock(&filled);
            state.result = Some(result);
            if let Some(waker) = state.waker.take() {
                waker.wake();
            }
        };
        let spawned = std::thread::Builder::new().name("moqui-http-dns".to_string()).spawn({
            let finish = finish.clone();
            move || finish(lookup(&host, 0).map(|found| Box::new(found.into_iter()) as reqwest::dns::Addrs))
        });
        if let Err(err) = spawned {
            finish(Err(Box::new(err)));
        }
        Self { shared }
    }
}

impl std::future::Future for Lookup {
    type Output = LookupResult;

    fn poll(self: std::pin::Pin<&mut Self>, cx: &mut std::task::Context<'_>) -> std::task::Poll<Self::Output> {
        let mut state = lock(&self.shared);
        match state.result.take() {
            Some(result) => std::task::Poll::Ready(result),
            None => {
                state.waker = Some(cx.waker().clone());
                std::task::Poll::Pending
            }
        }
    }
}

pub use crate::net::internal_address;

/// The headers of a request as they are sent: without those that frame its body, which the client writes from the body it
/// has. One a caller gave would be sent as it is, and a length that is not the body's lets the rest of the connection be
/// read as another request (OWASP ASVS 4.2.2).
fn sent_headers(headers: &[(String, String)]) -> impl Iterator<Item = &(String, String)> {
    headers.iter().filter(|(name, _)| {
        !name.eq_ignore_ascii_case("content-length") && !name.eq_ignore_ascii_case("transfer-encoding")
    })
}

fn has_content_type(headers: &[(String, String)]) -> bool {
    headers
        .iter()
        .any(|(name, _)| name.eq_ignore_ascii_case("content-type"))
}

fn check_header(name: &str, value: &str) -> Result<(), Error> {
    HeaderName::try_from(name)
        .map_err(|err| Error::new(format!("invalid HTTP header name {name}")).with_source(err))?;
    HeaderValue::try_from(value)
        .map_err(|err| Error::new(format!("invalid HTTP header value for {name}")).with_source(err))?;
    Ok(())
}

#[cfg(test)]
#[path = "http_tests.rs"]
mod tests;
