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

//! A page's request forwarded to the server (plans/archive/Mobile-Desktop.md §4, "One transport seam"). The page is on the
//! host's app scheme; its request goes to the same path on the account's server with the device key as the
//! `login_key` header, so the page has one origin, sends no cookies, needs no CSRF token (a header sign-in skips the
//! check) and never holds the key.
//!
//! Only plain request headers pass: the page cannot send a cookie, credentials of its own or an `Origin`. In the
//! answer the cookies are dropped and a redirect to the server is turned back into the app scheme's origin.
//!
//! The server lets a request with no `Origin` through, so the proxy is the cross-site check: a request another site
//! started (its `Origin` or `Sec-Fetch-Site` says so) is refused before it gets the key.

use std::collections::{HashMap, HashSet};
use std::sync::{Arc, Mutex};
use std::time::Duration;

use moqui_lib::error::Error;

use crate::http::client_with;
use crate::lan::{Routes, Target, Tried};

/// Minutes a forwarded request may take with its body: a large download or upload is slow, not stuck.
const TIMEOUT_MINUTES: u64 = 10;

/// Request headers the page may send on; others are dropped. The `x-moqui-` ones are those the client sends; the edge
/// link's (`x-moqui-edge-*`, `x-moqui-tunnel`) are not among them.
const REQUEST_HEADERS: [&str; 20] = [
    "accept",
    "accept-language",
    "content-type",
    "range",
    "if-range",
    "if-none-match",
    "if-modified-since",
    "x-requested-with",
    "x-moqui-page-trace",
    "x-moqui-client-modes",
    "x-moqui-page-path",
    // what the page was opened for, such as one household of several (docs/ui/Qvt-Client.md, "Page parameters")
    "x-moqui-page-parameters",
    // the suite of apps it is of ("Suites" there), which only chooses among what the account may open
    "x-moqui-suite",
    "x-moqui-qvt",
    "x-moqui-preferences",
    "x-moqui-preview",
    "x-moqui-aide",
    // the tab a request is of and the mark of one that looks for changes (Entity Watch)
    "x-moqui-tab",
    "x-moqui-watch-check",
    // the mark of what an act of Assist's makes the page ask, which may only read: never dropped
    "x-moqui-assist-act",
];

/// The methods a page may send.
const METHODS: [&str; 7] = ["GET", "HEAD", "POST", "PUT", "PATCH", "DELETE", "OPTIONS"];

/// Response headers the page does not get: the cookies (the key is the session), the hop-by-hop ones, the body's
/// length and encoding (the host hands the page the whole, decoded body), a Basic challenge (the page has no password
/// to give), what a server's answer could do to every account's pages and the shell (`Clear-Site-Data` wiping their
/// storage, a service worker's scope, a refresh or preloads elsewhere; plans/archive/Security-Review.md SEC-CLI-85) and, by
/// prefix, the CORS grants (no other site reads through the app's origin).
const DROPPED_RESPONSE_HEADERS: [&str; 14] = [
    "set-cookie",
    "set-cookie2",
    "connection",
    "keep-alive",
    "transfer-encoding",
    "content-length",
    "content-encoding",
    "strict-transport-security",
    "alt-svc",
    "www-authenticate",
    "clear-site-data",
    "service-worker-allowed",
    "refresh",
    "link",
];

/// A request of the page.
#[derive(Debug, Clone, Default)]
pub struct Request {
    pub method: String,
    /// The path and query on the app scheme, `/apps/x?y=1`.
    pub path: String,
    pub headers: Vec<(String, String)>,
    pub body: Vec<u8>,
}

/// The server's answer, its headers already made safe for the page, with the body still to read.
pub struct Upstream {
    pub status: u16,
    pub headers: Vec<(String, String)>,
    /// Answered on a local address, the server's public name out of reach ([`crate::lan`]).
    pub lan: bool,
    /// The bytes of the body, when the server says them of the body as it is read here.
    pub length: Option<u64>,
    response: reqwest::blocking::Response,
}

impl Upstream {
    /// The whole body, for an answer that is known to be small; a page's is read by [`crate::ranges::read`].
    ///
    /// # Errors
    ///
    /// Returns the transport's error when the body does not arrive.
    pub fn body(self) -> Result<Vec<u8>, Error> {
        self.response
            .bytes()
            .map(|bytes| bytes.to_vec())
            .map_err(|err| Error::new(crate::http::transport(err)))
    }

    /// Stream the body to `out`, for a download kept out of memory; answers the bytes written.
    ///
    /// # Errors
    ///
    /// Returns the transport's or the writer's error.
    pub fn copy_to(mut self, out: &mut dyn std::io::Write) -> Result<u64, Error> {
        self.response
            .copy_to(out)
            .map_err(|err| Error::new(crate::http::transport(err)))
    }

    /// The body as a stream, for a reader that bounds what it takes (an offline map's range, `crate::packages`).
    pub fn into_reader(self) -> Box<dyn std::io::Read + Send> {
        Box::new(self.response)
    }

    /// The file name of an attachment (`Content-Disposition: attachment`), which the host saves itself rather than
    /// hand the page a whole download in memory.
    pub fn attachment_name(&self) -> Option<String> {
        let disposition = header(&self.headers, "content-disposition")?;
        attachment_name(disposition)
    }
}

/// Forwards requests to the servers of the accounts, by their public names or, when those cannot be reached, on a
/// local address with the server's key pinned ([`crate::lan`]).
pub struct Proxy {
    http: reqwest::blocking::Client,
    routes: Arc<Routes>,
    /// The servers whose last answer refused this app as too old, with the oldest version each takes.
    outdated: Mutex<HashMap<String, String>>,
    /// The servers whose key was not one the app was built for when last reached by name ([`crate::pins`]).
    wrong_key: Mutex<HashSet<String>>,
}

impl Proxy {
    /// A proxy to the public names only.
    ///
    /// # Errors
    ///
    /// Returns an error when the HTTP client cannot be made.
    pub fn new() -> Result<Self, Error> {
        Self::with_routes(Arc::new(Routes::new(None)))
    }

    /// A proxy whose requests reach the servers of `routes`'s accounts on the LAN when their names cannot be reached.
    ///
    /// # Errors
    ///
    /// Returns an error when the HTTP client cannot be made.
    pub fn with_routes(routes: Arc<Routes>) -> Result<Self, Error> {
        Ok(Self {
            http: client_with(Duration::from_secs(TIMEOUT_MINUTES * 60))?,
            routes,
            outdated: Mutex::default(),
            wrong_key: Mutex::default(),
        })
    }

    /// The oldest version the server `base` takes, when its last answer refused this app as older ([`crate::outdated`]).
    pub fn refused_as_older(&self, base: &str) -> Option<String> {
        moqui_lib::sync::lock(&self.outdated).get(base).cloned()
    }

    /// Whether the server `base` was refused, when last reached by its name, for a key the app was not built for.
    pub fn wrong_key(&self, base: &str) -> bool {
        moqui_lib::sync::lock(&self.wrong_key).contains(base)
    }

    /// The paths to the accounts' servers.
    pub fn routes(&self) -> &Arc<Routes> {
        &self.routes
    }

    /// Forward `request` to `base`, with `key` when the account is signed in. `origin` is the app scheme's origin
    /// (`http://moqui-app.localhost`), where a redirect to the server is pointed back.
    ///
    /// # Errors
    ///
    /// Returns an error for a request another site started, a method a page does not send, a path that is not one on
    /// the server, a server that refuses this app as too old ([`crate::outdated`]: as one not reached, so nothing queued
    /// is taken as rejected), or the transport's when the server does not answer.
    pub fn send(&self, base: &str, key: Option<&str>, origin: &str, request: Request) -> Result<Upstream, Error> {
        self.forward(base, key, origin, request, None, None)
    }

    /// [`Self::send`] with the `Sec-Fetch-Site` the host derived for a page's request, which the runtimes do not give
    /// a custom scheme ([`site_by_origin`]): the server refuses a GET of a writing transition that another site started,
    /// as it does for a browser (plans/archive/Security-Review.md SEC-CLI-102). The page's own `Sec-Fetch-*` never go on.
    ///
    /// # Errors
    ///
    /// As [`Self::send`].
    pub fn send_from(
        &self,
        base: &str,
        key: Option<&str>,
        origin: &str,
        request: Request,
        site: Option<&'static str>,
    ) -> Result<Upstream, Error> {
        self.forward(base, key, origin, request, None, site)
    }

    /// [`Self::send`] with its own `timeout` (the whole request, its answer's body read included) in place of the
    /// proxy's, when given: a bounded run in the background.
    ///
    /// # Errors
    ///
    /// As [`Self::send`].
    pub fn send_within(
        &self,
        base: &str,
        key: Option<&str>,
        origin: &str,
        request: Request,
        timeout: Option<Duration>,
    ) -> Result<Upstream, Error> {
        self.forward(base, key, origin, request, timeout, None)
    }

    fn forward(
        &self,
        base: &str,
        key: Option<&str>,
        origin: &str,
        request: Request,
        timeout: Option<Duration>,
        site: Option<&'static str>,
    ) -> Result<Upstream, Error> {
        if cross_site(&request.headers, origin) {
            return Err(Error::new(format!("a request from another site: {}", request.path)));
        }
        let url = upstream_url(base, &request.path)?;
        let method_name = request.method.to_ascii_uppercase();
        if !METHODS.contains(&method_name.as_str()) {
            return Err(Error::new(format!("not a method a page sends: {}", request.method)));
        }
        let method = reqwest::Method::from_bytes(method_name.as_bytes())
            .map_err(|err| Error::new(format!("{}: {err}", request.method)))?;
        let headers = request_headers(&request.headers);
        let body = request.body;
        let mut lan = false;
        let sent = self.routes.route(base, |target| {
            let (client, url, host) = match target {
                Target::Internet => (self.http.clone(), url.clone(), None),
                Target::Lan { address, pins } => {
                    let client = self
                        .routes
                        .lan_client(pins, Duration::from_secs(TIMEOUT_MINUTES * 60))
                        .map_err(|err| Tried::Unreachable(err.to_string()))?;
                    let url = crate::lan::lan_url(base, *address, &request.path)
                        .map_err(|err| Tried::Unreachable(err.to_string()))?;
                    (client, url, Some(crate::lan::host_of(base)))
                }
            };
            let mut builder = client.request(method.clone(), &url);
            // on a local address the server's own name, as the public name gives it
            if let Some(host) = host {
                builder = builder.header("Host", host);
            }
            for (name, value) in &headers {
                builder = builder.header(name, value);
            }
            if let Some(site) = site {
                builder = builder.header("Sec-Fetch-Site", site);
            }
            if let Some(key) = key {
                builder = builder.header("login_key", key);
                // the server's speech for the shell's moqui.speech (plans/archive/Machine-Learning.md §2.6, §2.10): the
                // gateway takes the account's key as a bearer token, as OpenAI's clients send it, and nothing else
                if origin == crate::SHELL_ORIGIN && gateway_speech(&request.path) {
                    builder = builder.header("Authorization", format!("Bearer {key}"));
                }
            }
            if !body.is_empty() {
                builder = builder.body(body.clone());
            }
            if let Some(timeout) = timeout {
                builder = builder.timeout(timeout);
            }
            lan = matches!(target, Target::Lan { .. });
            let sent = builder.send();
            if !lan && sent.is_ok() {
                moqui_lib::sync::lock(&self.wrong_key).remove(base);
            }
            sent.map_err(|err| {
                let connect = err.is_connect();
                // the server, not the URL, which can hold a token (a share link's path, a query value): the hosts log this
                let text = format!("{base}: {}", crate::http::transport(err));
                if !lan && crate::pins::refused(&text) {
                    moqui_lib::sync::lock(&self.wrong_key).insert(base.to_string());
                }
                if connect {
                    Tried::Unreachable(text)
                } else {
                    Tried::Answered(text)
                }
            })
        });
        let response = sent.map_err(|tried| match tried {
            Tried::Unreachable(text) | Tried::Answered(text) => Error::new(text),
        })?;
        if let Some(oldest) = crate::outdated::by_refusal(&response) {
            let text = crate::outdated::message(&oldest);
            moqui_lib::sync::lock(&self.outdated).insert(base.to_string(), oldest);
            return Err(Error::new(text));
        }
        moqui_lib::sync::lock(&self.outdated).remove(base);
        let status = response.status().as_u16();
        let answered: Vec<(String, String)> = response
            .headers()
            .iter()
            .map(|(name, value)| (name.to_string(), String::from_utf8_lossy(value.as_bytes()).into_owned()))
            .collect();
        // one a cache kept says when it was made, not what time it is
        if let (Some(date), None) = (header(&answered, "date"), header(&answered, "age")) {
            self.routes.answered_at(base, date, crate::store::now_ms());
        }
        Ok(Upstream {
            status,
            headers: response_headers(&answered, base, origin),
            lan,
            length: response.content_length(),
            response,
        })
    }
}

/// The gateway's speech, which the shell's `moqui.speech` uses when the device has no model: the only paths its key
/// goes to as a bearer token.
pub const GATEWAY_SPEECH: [&str; 2] = ["/llm/v1/audio/transcriptions", "/llm/v1/audio/speech"];

/// Whether `path` (with any query) is one of [`GATEWAY_SPEECH`].
pub fn gateway_speech(path: &str) -> bool {
    let bare = path.split_once('?').map_or(path, |(bare, _)| bare);
    GATEWAY_SPEECH.contains(&bare)
}

/// Whether another site started the request: its `Origin` is not the app's, or its `Sec-Fetch-Site` is not
/// `same-origin` or `none` (typed in, or the app's own navigation). A request with neither is the app's.
pub fn cross_site(headers: &[(String, String)], origin: &str) -> bool {
    let other_origin = header(headers, "origin").is_some_and(|sent| !sent.eq_ignore_ascii_case(origin));
    let other_site = header(headers, "sec-fetch-site")
        .is_some_and(|site| !site.eq_ignore_ascii_case("same-origin") && !site.eq_ignore_ascii_case("none"));
    other_origin || other_site
}

/// The `Sec-Fetch-Site` of a request on a CEF app scheme, which Chromium does not send there, from its `Origin`: the
/// runtime gives every request of a window's main frame the frame's origin when the page sent none (tauri-runtime-cef
/// `request_handler.rs`, its `initiator_origin`) and leaves a subframe's alone. So the app's `origin` is the main
/// frame's own (`same-origin`); none, or another, is a frame inside the page (a frame of another origin a server page
/// embeds, which can start a nested frame or an image of a writing transition) or not the page (`cross-site`).
/// Android's WebView gives no such sign, so the phone's host derives none (SEC-CLI-102).
pub fn site_by_origin(sent_origin: Option<&str>, origin: &str) -> &'static str {
    if sent_origin.is_some_and(|sent| sent.trim().eq_ignore_ascii_case(origin)) {
        "same-origin"
    } else {
        "cross-site"
    }
}

/// The server url of a page's path: `base` and the path, which must be an absolute path on it (not `//host`, not a
/// url of its own), so a page can reach no other server through the proxy.
///
/// # Errors
///
/// Returns an error for a path that is not an absolute path.
pub fn upstream_url(base: &str, path: &str) -> Result<String, Error> {
    let plain = path.starts_with('/') && !path.starts_with("//") && !path.contains('\\') && !path.contains('#');
    if !plain || path.chars().any(char::is_control) {
        return Err(Error::new(format!("not a path on the server: {path}")));
    }
    Ok(format!("{base}{path}"))
}

/// The request headers the page may send on.
pub fn request_headers(headers: &[(String, String)]) -> Vec<(String, String)> {
    headers
        .iter()
        .filter(|(name, _)| REQUEST_HEADERS.contains(&name.to_ascii_lowercase().as_str()))
        .cloned()
        .collect()
}

/// The response headers the page gets, with a redirect to the server pointed at `origin`.
pub fn response_headers(headers: &[(String, String)], base: &str, origin: &str) -> Vec<(String, String)> {
    headers
        .iter()
        .filter(|(name, _)| {
            let name = name.to_ascii_lowercase();
            !DROPPED_RESPONSE_HEADERS.contains(&name.as_str()) && !name.starts_with("access-control-")
        })
        .map(|(name, value)| {
            if name.eq_ignore_ascii_case("location") {
                (name.clone(), rewrite_location(value, base, origin))
            } else {
                (name.clone(), value.clone())
            }
        })
        .collect()
}

/// A `Location` on the server as the same path under `origin`; one elsewhere (an SSO provider) as it is. The server
/// is matched by host and port, http or https alike (a server behind a TLS proxy may name itself with http), and its
/// base path (`https://host/moqui`) is taken off, as the page's paths do not carry it.
pub fn rewrite_location(location: &str, base: &str, origin: &str) -> String {
    // a path relative to the request resolves on the app's origin as on the server's
    let relative = !location.starts_with('/') && reqwest::Url::parse(location).is_err();
    let Ok(base_url) = reqwest::Url::parse(base) else {
        return location.to_string();
    };
    if relative {
        return location.to_string();
    }
    let Ok(target) = base_url.join(location) else {
        return location.to_string();
    };
    let web = |url: &reqwest::Url| matches!(url.scheme(), "http" | "https");
    let same_server = web(&target)
        && target.host_str().map(str::to_ascii_lowercase) == base_url.host_str().map(str::to_ascii_lowercase)
        && port_of(&target) == port_of(&base_url);
    if !same_server {
        return location.to_string();
    }
    // a path of the server outside its base path is no path of the page's: the server's own url, which opens outside
    let base_path = base_url.path().trim_end_matches('/');
    let Some(rest) = target.path().strip_prefix(base_path) else {
        return target.to_string();
    };
    if !(rest.is_empty() || rest.starts_with('/')) {
        return target.to_string();
    }
    let mut out = format!("{origin}{}", if rest.is_empty() { "/" } else { rest });
    if let Some(query) = target.query() {
        out.push('?');
        out.push_str(query);
    }
    if let Some(fragment) = target.fragment() {
        out.push('#');
        out.push_str(fragment);
    }
    out
}

/// The port of a url as the server is reached: the one given, else the default of https, so `http://host` and
/// `https://host` match (a TLS proxy in front) and `https://host:443` matches `https://host`.
fn port_of(url: &reqwest::Url) -> u16 {
    url.port().unwrap_or(443)
}

/// The value of a header, by name in any case.
pub fn header<'a>(headers: &'a [(String, String)], name: &str) -> Option<&'a str> {
    headers
        .iter()
        .find(|(key, _)| key.eq_ignore_ascii_case(name))
        .map(|(_, value)| value.as_str())
}

/// Whether `c` is a Unicode format character that changes how the text around it shows without showing itself: the
/// bidirectional marks, embeddings, overrides and isolates, the zero-width characters, and the byte-order mark.
fn format_character(c: char) -> bool {
    matches!(
        c,
        '\u{061C}'
            | '\u{200B}'..='\u{200F}'
            | '\u{202A}'..='\u{202E}'
            | '\u{2060}'..='\u{2064}'
            | '\u{2066}'..='\u{2069}'
            | '\u{FEFF}'
    )
}

/// The file name of an `attachment` disposition (`filename*=UTF-8''…` first, then `filename=`), as a plain name with
/// no directory in it; `download` when it names none.
#[must_use]
pub fn attachment_name(disposition: &str) -> Option<String> {
    let mut parts = disposition.split(';').map(str::trim);
    if !parts.next()?.eq_ignore_ascii_case("attachment") {
        return None;
    }
    let mut plain = None;
    let mut extended = None;
    for part in parts {
        let Some((name, value)) = part.split_once('=') else {
            continue;
        };
        let value = value.trim().trim_matches('"');
        match name.trim().to_ascii_lowercase().as_str() {
            "filename*" => {
                let encoded = value.split_once("''").map_or(value, |(_, rest)| rest);
                extended = Some(percent_decode(encoded));
            }
            "filename" => plain = Some(value.to_string()),
            _ => {}
        }
    }
    Some(file_name(&extended.or(plain).unwrap_or_default()))
}

/// The most bytes of a [`file_name`]: a file system takes 255, a `.part` or a number beside it included.
const NAME_MAX: usize = 200;

/// `name`, a server's or a page's, as a plain name to save a file under, with no directory in it; `download` when
/// nothing is left of it. A run of white space is one, so a long one does not put the extension out of sight.
#[must_use]
pub fn file_name(name: &str) -> String {
    let name = name.rsplit(['/', '\\']).next().unwrap_or("");
    // a name any desktop can save: no characters Windows refuses, no leading dot, no trailing dot or space; no
    // character that reorders or hides what follows it, as a right-to-left override makes `invoice\u{202E}fdp.exe`
    // read as a PDF (SEC-CLI-87)
    let name: String = name
        .chars()
        .map(|c| {
            if c.is_control() || format_character(c) || matches!(c, ':' | '*' | '?' | '"' | '<' | '>' | '|') {
                '_'
            } else {
                c
            }
        })
        .collect();
    let mut space = false;
    let name: String = name
        .chars()
        .filter(|c| {
            let again = space && c.is_whitespace();
            space = c.is_whitespace();
            !again
        })
        .collect();
    let name = name.trim().trim_start_matches('.').trim_end_matches(['.', ' ']);
    let stem = name.split('.').next().unwrap_or("").to_ascii_uppercase();
    let numbered = stem.len() == 4
        && (stem.starts_with("COM") || stem.starts_with("LPT"))
        && stem.ends_with(|c: char| c.is_ascii_digit());
    let reserved = matches!(stem.as_str(), "CON" | "PRN" | "AUX" | "NUL") || numbered;
    match (name.is_empty(), reserved) {
        (true, _) => "download".to_string(),
        (false, true) => format!("_{name}"),
        (false, false) => clipped_name(name),
    }
}

/// `name` in at most [`NAME_MAX`] bytes, its extension kept.
fn clipped_name(name: &str) -> String {
    if name.len() <= NAME_MAX {
        return name.to_string();
    }
    let (stem, extension) = name
        .rsplit_once('.')
        .filter(|(_, extension)| extension.len() <= 16)
        .unwrap_or((name, ""));
    let dot = usize::from(!extension.is_empty());
    let mut end = stem.len().min(NAME_MAX - extension.len() - dot);
    while !stem.is_char_boundary(end) {
        end -= 1;
    }
    let stem = stem[..end].trim_end();
    if extension.is_empty() {
        stem.to_string()
    } else {
        format!("{stem}.{extension}")
    }
}

/// `%XX` decoded as UTF-8, lossy.
fn percent_decode(text: &str) -> String {
    let mut bytes = Vec::with_capacity(text.len());
    let mut rest = text.as_bytes();
    while let Some((&first, tail)) = rest.split_first() {
        if first == b'%' {
            if let Some(byte) = tail
                .get(..2)
                .and_then(|hex| std::str::from_utf8(hex).ok())
                .and_then(|hex| u8::from_str_radix(hex, 16).ok())
            {
                bytes.push(byte);
                rest = &tail[2..];
                continue;
            }
        }
        bytes.push(first);
        rest = tail;
    }
    String::from_utf8_lossy(&bytes).into_owned()
}

#[cfg(test)]
#[path = "proxy_tests.rs"]
mod tests;
