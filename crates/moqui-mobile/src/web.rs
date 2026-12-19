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

//! A server page's request to the web through the app (`moquiDesktop.webRequest`): a page that runs a script it does
//! not trust (a plugin in a sandboxed frame) relays the script's requests here. The WebView's CORS does not apply, so
//! the page can read an API that sends no CORS headers.
//!
//! The limits, checked here and not in the page:
//! - **the account's hosts**: the URL's host must be on the list the page's account's server publishes
//!   (`server.features.webHosts` of its client config, the conf's `client-pages@web-hosts`); the page names none.
//!   `*.example.com` takes the subdomains of example.com, not example.com. No IP address, no `localhost` and none of
//!   the app's own hosts. The request is the account's: it is refused while a navigation is under way or the page is
//!   not the current account's (`commands::web_request`);
//! - **public addresses only**: a name is resolved and refused when any address is not public (loopback, private,
//!   link-local, CGNAT, ULA, an IPv4-mapped one of these; `moqui_lib::http::PublicOnly`), on each redirect too, and no
//!   proxy is used;
//! - **https only**, on port 443, with no user or password in the URL;
//! - **no cookies**: no cookie store, a `Cookie` header is dropped, and `Set-Cookie` is not handed back;
//! - each redirect is checked again (at most [`REDIRECTS_MAX`]); one to another host drops `Authorization` and the
//!   page's own headers, as fetch does;
//! - at most [`BODY_MAX`] bytes each way, [`TIMEOUT_SECONDS`] for the whole request with its redirects, and
//!   [`AT_ONCE`] requests at a time (one more is refused);
//! - no `Accept-Encoding` (the body is not decompressed here); a body that is not text comes back as `bodyBase64`.
//!
//! Only a server page (`moqui-app`) in the main webview may ask (`commands::web_request`); the shell has no use for it.

use std::io::Read;
use std::sync::atomic::{AtomicUsize, Ordering};
use std::sync::{Arc, OnceLock};
use std::time::{Duration, Instant};

use base64::Engine as _;
use serde::Serialize;
use tauri::Url;

/// The most hosts one list holds.
pub(crate) const HOSTS_MAX: usize = 64;
/// The most bytes of a request or response body.
pub(crate) const BODY_MAX: usize = 8 * 1024 * 1024;
/// The most redirects one request follows.
pub(crate) const REDIRECTS_MAX: usize = 5;
/// The time limit of one request, redirects and the body included.
pub(crate) const TIMEOUT_SECONDS: u64 = 30;
/// The most web requests at a time.
pub(crate) const AT_ONCE: usize = 4;
const URL_MAX: usize = 8192;
const HEADERS_MAX: usize = 64;

/// The answer to the page: the status, the headers (lower-case names, no `Set-Cookie`), the body as text when it is
/// text (UTF-8, by its type), else in `bodyBase64`, and the URL after redirects.
#[derive(Debug, Serialize)]
#[serde(rename_all = "camelCase")]
pub(crate) struct WebAnswer {
    pub status: u16,
    pub headers: Vec<(String, String)>,
    pub body: String,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub body_base64: Option<String>,
    pub url: String,
}

/// A count of the requests running, with a most: [`Slots::take`] gives a slot while one is free.
pub(crate) struct Slots {
    taken: AtomicUsize,
    most: usize,
}

/// A slot of [`Slots`], given back when dropped.
pub(crate) struct Slot<'a>(&'a Slots);

impl Slots {
    pub(crate) const fn new(most: usize) -> Self {
        Self {
            taken: AtomicUsize::new(0),
            most,
        }
    }

    /// A slot, or none when all are taken.
    pub(crate) fn take(&self) -> Option<Slot<'_>> {
        self.taken
            .try_update(Ordering::AcqRel, Ordering::Acquire, |taken| {
                (taken < self.most).then_some(taken + 1)
            })
            .ok()
            .map(|_| Slot(self))
    }

    /// A slot, waiting up to `wait` for one.
    pub(crate) fn take_within(&self, wait: Duration) -> Option<Slot<'_>> {
        let until = Instant::now() + wait;
        loop {
            if let Some(slot) = self.take() {
                return Some(slot);
            }
            if Instant::now() >= until {
                return None;
            }
            std::thread::sleep(Duration::from_millis(20));
        }
    }
}

impl Drop for Slot<'_> {
    fn drop(&mut self) {
        self.0.taken.fetch_sub(1, Ordering::AcqRel);
    }
}

static SLOTS: Slots = Slots::new(AT_ONCE);

/// One allow-list entry, checked: a lower-case DNS name with at least one dot, or `*.` and one.
pub(crate) fn host_entry(entry: &str) -> Result<String, String> {
    let entry = entry.trim().to_ascii_lowercase();
    let name = entry.strip_prefix("*.").unwrap_or(&entry);
    let labels_ok = name.split('.').all(|label| {
        !label.is_empty()
            && label.len() <= 63
            && label.chars().all(|c| c.is_ascii_alphanumeric() || c == '-')
            && !label.starts_with('-')
            && !label.ends_with('-')
    });
    let all_digits = name.split('.').all(|label| label.chars().all(|c| c.is_ascii_digit()));
    if name.len() > 253 || !name.contains('.') || !labels_ok || all_digits || crate::host::own_host(name) {
        return Err(format!("Not a host on the list: {entry}"));
    }
    Ok(entry)
}

/// The account's allow-list, checked: 1 to [`HOSTS_MAX`] entries; an entry that is not a host is left out (and
/// logged), so one bad entry in the server's conf does not stop the rest.
pub(crate) fn host_list(hosts: &[String]) -> Result<Vec<String>, String> {
    let checked: Vec<String> = hosts
        .iter()
        .take(HOSTS_MAX)
        .filter_map(|entry| host_entry(entry).map_err(|err| log::warn!("{err}")).ok())
        .collect();
    if checked.is_empty() {
        return Err("This account's server allows no hosts for this".to_string());
    }
    Ok(checked)
}

/// Whether `host` (a URL's, lower case) is on the checked allow-list.
pub(crate) fn host_allowed(host: &str, allowed: &[String]) -> bool {
    allowed.iter().any(|entry| match entry.strip_prefix("*.") {
        Some(parent) => {
            host.len() > parent.len() + 1 && host.ends_with(parent) && host[..host.len() - parent.len()].ends_with('.')
        }
        None => host == entry,
    })
}

/// `text` as a URL the request may go to: https, port 443, no user or password, a DNS host on the allow-list.
pub(crate) fn allowed_url(text: &str, allowed: &[String]) -> Result<Url, String> {
    if text.len() > URL_MAX {
        return Err("The URL is too long".to_string());
    }
    let url = Url::parse(text.trim()).map_err(|err| format!("Not a URL: {err}"))?;
    if url.scheme() != "https" {
        return Err("Only https".to_string());
    }
    if !url.username().is_empty() || url.password().is_some() {
        return Err("No user or password in the URL".to_string());
    }
    if url.port().is_some_and(|port| port != 443) {
        return Err("Only port 443".to_string());
    }
    // domain() is none for an IP address
    match url.domain().map(str::to_ascii_lowercase) {
        Some(host) if host_allowed(&host, allowed) => Ok(url),
        Some(host) => Err(format!("The host {host} is not on the list")),
        None => Err("The URL must name a host, not an address".to_string()),
    }
}

/// Whether the page may set the request header `name` (lower case): not the cookies, the host, the encoding, the
/// body's framing or the connection's.
pub(crate) fn header_allowed(name: &str) -> bool {
    !matches!(
        name,
        "cookie"
            | "cookie2"
            | "host"
            | "accept-encoding"
            | "content-length"
            | "transfer-encoding"
            | "connection"
            | "keep-alive"
            | "upgrade"
            | "te"
            | "trailer"
            | "expect"
    ) && !name.starts_with("proxy-")
        && !name.starts_with("sec-")
}

/// Whether the header `name` (lower case, [`header_allowed`]) goes on a hop: all of them to the first URL's host, and
/// after a redirect to another host only the ones that say nothing of the caller (as fetch drops `Authorization`).
pub(crate) fn header_on_hop(name: &str, same_host: bool) -> bool {
    same_host
        || matches!(
            name,
            "accept" | "accept-language" | "content-language" | "content-type" | "user-agent"
        )
}

/// Whether a body of the content type `content_type` is handed back as text: text, JSON, XML, JavaScript and forms.
pub(crate) fn text_type(content_type: Option<&str>) -> bool {
    let Some(given) = content_type else { return false };
    let essence = given.split(';').next().unwrap_or("").trim().to_ascii_lowercase();
    essence.starts_with("text/")
        || essence.ends_with("+json")
        || essence.ends_with("+xml")
        || matches!(
            essence.as_str(),
            "application/json"
                | "application/xml"
                | "application/javascript"
                | "application/ecmascript"
                | "application/x-www-form-urlencoded"
        )
}

/// The body for the page: as text when its type is text and it is UTF-8, else base64.
pub(crate) fn answer_body(content_type: Option<&str>, bytes: Vec<u8>) -> (String, Option<String>) {
    if text_type(content_type) {
        match String::from_utf8(bytes) {
            Ok(text) => (text, None),
            Err(err) => (
                String::new(),
                Some(base64::engine::general_purpose::STANDARD.encode(err.into_bytes())),
            ),
        }
    } else if bytes.is_empty() {
        (String::new(), None)
    } else {
        (
            String::new(),
            Some(base64::engine::general_purpose::STANDARD.encode(bytes)),
        )
    }
}

/// The time left before `deadline`, or an error when there is none.
pub(crate) fn time_left(deadline: Instant, now: Instant) -> Result<Duration, String> {
    let left = deadline.saturating_duration_since(now);
    if left.is_zero() {
        return Err(format!("The request took more than {TIMEOUT_SECONDS} s"));
    }
    Ok(left)
}

/// The method, checked: GET, HEAD or POST.
pub(crate) fn method(text: &str) -> Result<reqwest::Method, String> {
    match text.trim().to_ascii_uppercase().as_str() {
        "" | "GET" => Ok(reqwest::Method::GET),
        "HEAD" => Ok(reqwest::Method::HEAD),
        "POST" => Ok(reqwest::Method::POST),
        other => Err(format!("Not a method the page may use: {other}")),
    }
}

/// Seconds between HTTP/2 pings, and how long a ping waits for its answer (moqui-client's own, src/http.rs).
const PING_SECONDS: u64 = 5;
/// Seconds of silence before a TCP keep-alive probe and between probes, and the probes unanswered before it closes.
const PROBE_SECONDS: u64 = 5;
const PROBE_RETRIES: u32 = 3;

/// A client for the web, shared by the requests and the media relay: no redirects of its own, no cookies, no proxy,
/// and names resolved to public addresses only. An idle connection closes after a few seconds: after a network change
/// an old one can be dead, and a request on it waits for its whole timeout. A connection in use is checked too: an
/// HTTP/2 one (YouTube's, which carries every range of the relay at once and so is never idle) with pings, an HTTP/1.1
/// one with TCP keep-alive probes, so a VPN or Wi-Fi switch does not leave every later request on a dead connection.
pub(crate) fn client() -> Result<&'static reqwest::blocking::Client, String> {
    static CLIENT: OnceLock<Result<reqwest::blocking::Client, String>> = OnceLock::new();
    CLIENT
        .get_or_init(|| {
            reqwest::blocking::Client::builder()
                .redirect(reqwest::redirect::Policy::none())
                .no_proxy()
                .dns_resolver(Arc::new(moqui_lib::http::PublicOnly))
                .connect_timeout(Duration::from_secs(10))
                .pool_idle_timeout(Duration::from_secs(5))
                .tcp_keepalive(Duration::from_secs(PROBE_SECONDS))
                .tcp_keepalive_interval(Duration::from_secs(PROBE_SECONDS))
                .tcp_keepalive_retries(PROBE_RETRIES)
                .http2_keep_alive_interval(Duration::from_secs(PING_SECONDS))
                .http2_keep_alive_timeout(Duration::from_secs(PING_SECONDS))
                .http2_keep_alive_while_idle(true)
                .build()
                .map_err(|err| format!("HTTP client: {err}"))
        })
        .as_ref()
        .map_err(Clone::clone)
}

/// The text of a request that got no answer from `host`: what went wrong in plain words, then the innermost cause.
/// reqwest's own text is only "error sending request"; the cause (no DNS answer, no route, refused, cut, TLS, time)
/// is in its source chain. The words stay clear of the ones a page reads as a video it may not play.
pub(crate) fn send_error(err: &reqwest::Error, host: &str) -> String {
    let (causes, kind) = error_chain(std::error::Error::source(err));
    send_error_text(err.is_timeout(), err.is_connect(), &causes, kind, host)
}

/// The text of an answer from `host` whose body stopped part way, as [`send_error`] for a request: reqwest's own text
/// is only "error decoding response body", the cause (most often a connection cut by a network change) in its chain.
pub(crate) fn read_error(err: &std::io::Error, host: &str) -> String {
    let (timeout, (causes, kind)) = match err.get_ref().and_then(|inner| inner.downcast_ref::<reqwest::Error>()) {
        Some(inner) => (inner.is_timeout(), error_chain(std::error::Error::source(inner))),
        None => (false, error_chain(Some(err))),
    };
    read_error_text(timeout, &causes, kind, host)
}

/// The texts of an error chain from `first` on, outer first and without repeats, and the first I/O error's kind.
fn error_chain(first: Option<&(dyn std::error::Error + 'static)>) -> (Vec<String>, Option<std::io::ErrorKind>) {
    let mut causes: Vec<String> = Vec::new();
    let mut kind = None;
    let mut source = first;
    while let Some(cause) = source {
        if let Some(io) = cause.downcast_ref::<std::io::Error>() {
            kind = kind.or(Some(io.kind()));
        }
        let text = cause.to_string();
        if !text.is_empty() && !causes.contains(&text) {
            causes.push(text);
        }
        source = cause.source();
    }
    (causes, kind)
}

/// [`send_error`] from its parts: `causes` outer first, `kind` the first I/O error's kind.
pub(crate) fn send_error_text(
    timeout: bool,
    connect: bool,
    causes: &[String],
    kind: Option<std::io::ErrorKind>,
    host: &str,
) -> String {
    let what = failure_reason(timeout, causes, kind, host).unwrap_or_else(|| {
        if connect {
            format!("No connection to {host}")
        } else {
            format!("The request to {host} failed")
        }
    });
    with_cause(what, causes)
}

/// [`read_error`] from its parts, as [`send_error_text`].
pub(crate) fn read_error_text(
    timeout: bool,
    causes: &[String],
    kind: Option<std::io::ErrorKind>,
    host: &str,
) -> String {
    let what = failure_reason(timeout, causes, kind, host)
        .unwrap_or_else(|| format!("The answer from {host} stopped part way"));
    with_cause(what, causes)
}

/// What went wrong, in plain words, when the error's chain says.
fn failure_reason(timeout: bool, causes: &[String], kind: Option<std::io::ErrorKind>, host: &str) -> Option<String> {
    use std::io::ErrorKind;
    let all = causes.join(": ").to_ascii_lowercase();
    let what = if timeout || kind == Some(ErrorKind::TimedOut) {
        format!("No answer from {host} in time")
    } else if all.contains("internal address") || all.contains("link-local address") {
        format!("The DNS answer for {host} is a local address (a VPN or DNS filter may block it)")
    } else if all.contains("dns error")
        || all.contains("lookup")
        || all.contains("resolve")
        || all.contains("name or service")
    {
        format!("No DNS answer for {host} (offline, or the DNS server did not answer)")
    } else if kind == Some(ErrorKind::ConnectionRefused) {
        format!("{host} refused the connection")
    } else if matches!(
        kind,
        Some(
            ErrorKind::ConnectionReset
                | ErrorKind::ConnectionAborted
                | ErrorKind::BrokenPipe
                | ErrorKind::UnexpectedEof
        )
    ) || all.contains("connection closed")
    {
        format!("The connection to {host} was cut (the network changed?)")
    } else if matches!(
        kind,
        Some(ErrorKind::NetworkUnreachable | ErrorKind::HostUnreachable | ErrorKind::NetworkDown)
    ) || all.contains("unreachable")
    {
        format!("No route to {host} (offline, or the VPN is reconnecting)")
    } else if all.contains("certificate") || all.contains("tls") || all.contains("handshake") {
        format!("The secure connection to {host} failed")
    } else {
        return None;
    };
    Some(what)
}

/// `what`, then the innermost cause in brackets.
fn with_cause(what: String, causes: &[String]) -> String {
    match causes.last() {
        Some(cause) => format!("{what} ({cause})"),
        None => what,
    }
}

/// The request, with its checks: see the module's text; `hosts` is the account's list. Blocking: the command runs it
/// off the main thread.
pub(crate) fn request(
    method_text: &str,
    url: &str,
    headers: &[(String, String)],
    body: Option<&str>,
    hosts: &[String],
) -> Result<WebAnswer, String> {
    let deadline = Instant::now() + Duration::from_secs(TIMEOUT_SECONDS);
    let allowed = host_list(hosts)?;
    let mut url = allowed_url(url, &allowed)?;
    let first_host = url.host_str().map(str::to_ascii_lowercase);
    let mut method = method(method_text)?;
    if headers.len() > HEADERS_MAX {
        return Err(format!("At most {HEADERS_MAX} headers"));
    }
    let mut body = body.map(str::to_string);
    if body.as_ref().is_some_and(|body| body.len() > BODY_MAX) {
        return Err("The body is too long".to_string());
    }
    let _slot = SLOTS
        .take()
        .ok_or_else(|| format!("More than {AT_ONCE} web requests at once"))?;
    let client = client()?;
    for _ in 0..=REDIRECTS_MAX {
        let same_host = url.host_str().map(str::to_ascii_lowercase) == first_host;
        let mut builder = client
            .request(method.clone(), url.clone())
            .timeout(time_left(deadline, Instant::now())?);
        for (name, value) in headers {
            let name = name.trim().to_ascii_lowercase();
            if header_allowed(&name) && header_on_hop(&name, same_host) {
                builder = builder.header(name.as_str(), value.as_str());
            }
        }
        if let Some(body) = &body {
            builder = builder.body(body.clone());
        }
        let host = url.host_str().unwrap_or_default().to_string();
        let response = builder.send().map_err(|err| send_error(&err, &host))?;
        let status = response.status();
        if status.is_redirection() {
            if let Some(location) = response.headers().get(reqwest::header::LOCATION) {
                let location = location
                    .to_str()
                    .map_err(|_| "A redirect to a URL that is not text".to_string())?;
                let next = url
                    .join(location)
                    .map_err(|err| format!("A redirect to no URL: {err}"))?;
                url = allowed_url(next.as_str(), &allowed)?;
                // 307 and 308 keep the method and body; the rest are a GET
                if !matches!(status.as_u16(), 307 | 308) {
                    method = reqwest::Method::GET;
                    body = None;
                }
                continue;
            }
        }
        let answer_headers = response
            .headers()
            .iter()
            .filter(|(name, _)| !matches!(name.as_str(), "set-cookie" | "set-cookie2"))
            .filter_map(|(name, value)| {
                value
                    .to_str()
                    .ok()
                    .map(|value| (name.as_str().to_string(), value.to_string()))
            })
            .collect();
        let content_type = response
            .headers()
            .get(reqwest::header::CONTENT_TYPE)
            .and_then(|value| value.to_str().ok())
            .map(str::to_string);
        let mut bytes = Vec::new();
        response
            .take(BODY_MAX as u64 + 1)
            .read_to_end(&mut bytes)
            .map_err(|err| read_error(&err, url.host_str().unwrap_or_default()))?;
        if bytes.len() > BODY_MAX {
            return Err("The answer is too long".to_string());
        }
        let (body, body_base64) = answer_body(content_type.as_deref(), bytes);
        return Ok(WebAnswer {
            status: status.as_u16(),
            headers: answer_headers,
            body,
            body_base64,
            url: url.to_string(),
        });
    }
    Err(format!("More than {REDIRECTS_MAX} redirects"))
}

#[cfg(test)]
#[path = "web_tests.rs"]
mod tests;
