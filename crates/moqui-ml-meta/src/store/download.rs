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

//! A catalog model's files downloaded for [`super::Store::fetch`] (plans/archive/Machine-Learning.md §2.3, "How catalog
//! models arrive"), over the HTTP client a host supplies as a [`Transport`]: the server's outbound client (moqui-llm's
//! `HttpFetch`) and the standalone helper's `moqui-ml-helper pull` (plans/archive/Candle-Vulkan.md §6, RH3) share this one
//! [`Download`]. Reference: docs/ai/Built-In-Models.md, `moqui models`.
//!
//! - One file at a time as a stream, resumed with a `Range` request; a `206` whose `Content-Range` starts elsewhere is
//!   asked again for the whole file.
//! - A redirect (Hugging Face's to its CDN) is followed here, not by the transport: https only, at most
//!   [`MAX_REDIRECTS`], with no header but the `Range` (nothing that could identify the host).
//! - A download that brings no byte for its stall time ([`STALL`]), or whose stop flag is set, is stopped: the
//!   transport closes its connection when its [`Get::abort`] says so.

use std::io::Read;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex, PoisonError};
use std::time::{Duration, Instant};

use super::{Fetch, Sink};

/// The most redirects a download follows.
pub const MAX_REDIRECTS: usize = 5;
/// The longest one file's download may take; a fetch stopped by it resumes where it stopped.
pub const FILE_TIMEOUT: Duration = Duration::from_secs(6 * 3600);
/// A download that brings no byte for this long is stopped (and resumes at the next fetch).
pub const STALL: Duration = Duration::from_secs(60);

/// Whether a request should stop now; a transport asks it while it waits for an answer's head or its body.
pub type Abort = Arc<dyn Fn() -> bool + Send + Sync>;

/// One GET of a download.
pub struct Get {
    pub url: String,
    /// The `Range` of a resumed file, else none: no other header goes to the model's host.
    pub headers: Vec<(String, String)>,
    /// The whole exchange's limit, the body's read included.
    pub timeout: Duration,
    /// Set once the download is stopped (its flag, or no byte for its stall time): the transport then drops the request
    /// and closes its connection, before the head or in the body.
    pub abort: Abort,
}

/// The head of a [`Get`]'s answer, and its body still to be read.
pub struct Answer {
    pub status: u16,
    pub headers: Vec<(String, String)>,
    pub reader: Box<dyn Read + Send>,
}

/// A host's HTTP client, as a download uses it.
pub trait Transport {
    /// Sends `get` and returns once the answer's head is in. A redirect is answered as it is, never followed.
    ///
    /// # Errors
    ///
    /// The request failed before the head (a network failure, a refused address, its abort set), said with the URL as
    /// [`Transport::redacted`] shows it.
    fn get(&self, get: Get) -> Result<Answer, String>;

    /// `url` as a message shows it: `scheme://host/path`, no user, password, query or fragment (a CDN's signed link
    /// carries its token in its query).
    fn redacted(&self, url: &str) -> String {
        redacted(url)
    }

    /// A status's reason phrase, for a message.
    fn reason(&self, status: u16) -> &'static str {
        reason(status)
    }
}

/// The store's downloads over a [`Transport`]: a stream per file, stopped when no byte comes for its stall time or when
/// its stop flag is set (the engine's shutdown), and then the connection is closed.
#[derive(Debug, Clone)]
pub struct Download<T> {
    transport: T,
    stop: Option<Arc<AtomicBool>>,
    stall: Duration,
}

impl<T: Default> Default for Download<T> {
    fn default() -> Self {
        Download::new(T::default())
    }
}

impl<T: Default> Download<T> {
    /// A download over the default transport that stops once `stop` is set.
    pub fn stopped_by(stop: Arc<AtomicBool>) -> Download<T> {
        Download::new(T::default()).with_stop(stop)
    }
}

impl<T> Download<T> {
    /// Downloads over `transport`, stalled after [`STALL`].
    pub fn new(transport: T) -> Download<T> {
        Download {
            transport,
            stop: None,
            stall: STALL,
        }
    }

    /// Stops once `stop` is set.
    #[must_use]
    pub fn with_stop(mut self, stop: Arc<AtomicBool>) -> Download<T> {
        self.stop = Some(stop);
        self
    }

    /// Stops when no byte comes for `stall`.
    #[must_use]
    pub fn with_stall(mut self, stall: Duration) -> Download<T> {
        self.stall = stall;
        self
    }

    /// The transport.
    pub fn transport(&self) -> &T {
        &self.transport
    }
}

/// When a download is stopped: its stop flag, or no byte since `last` for `stall`.
pub fn download_abort(stop: Option<Arc<AtomicBool>>, stall: Duration, last: Arc<Mutex<Instant>>) -> Abort {
    Arc::new(move || {
        stop.as_ref().is_some_and(|stop| stop.load(Ordering::SeqCst))
            || last.lock().unwrap_or_else(PoisonError::into_inner).elapsed() >= stall
    })
}

/// The first byte of a `Content-Range: bytes <first>-<last>/<size>`.
pub fn range_start(headers: &[(String, String)]) -> Option<u64> {
    let value = headers
        .iter()
        .find(|(name, _)| name.eq_ignore_ascii_case("content-range"))
        .map(|(_, value)| value.trim())?;
    value.strip_prefix("bytes ")?.split('-').next()?.trim().parse().ok()
}

/// A redirect's `Location` against the URL it came from.
///
/// # Errors
///
/// Either does not read as a URL.
pub fn joined(base: &str, location: &str) -> Result<String, String> {
    let base = url::Url::parse(base).map_err(|error| format!("{base}: {error}"))?;
    base.join(location)
        .map(String::from)
        .map_err(|error| format!("the redirect to {location}: {error}"))
}

/// `scheme://host/path` with no user, password, query or fragment, for messages and logs.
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

/// The reason phrase of a status a download may meet.
pub fn reason(status: u16) -> &'static str {
    match status {
        200 => "OK",
        206 => "Partial Content",
        301 => "Moved Permanently",
        302 => "Found",
        303 => "See Other",
        307 => "Temporary Redirect",
        308 => "Permanent Redirect",
        400 => "Bad Request",
        401 => "Unauthorized",
        403 => "Forbidden",
        404 => "Not Found",
        408 => "Request Timeout",
        410 => "Gone",
        416 => "Range Not Satisfiable",
        429 => "Too Many Requests",
        500 => "Internal Server Error",
        502 => "Bad Gateway",
        503 => "Service Unavailable",
        504 => "Gateway Timeout",
        _ => "",
    }
}

impl<T: Transport> Fetch for Download<T> {
    fn get(&self, url: &str, offset: u64, sink: &mut dyn Sink) -> Result<(), String> {
        let transport = &self.transport;
        let mut at = url.to_string();
        let mut offset = offset;
        let last = Arc::new(Mutex::new(Instant::now()));
        let abort = download_abort(self.stop.clone(), self.stall, Arc::clone(&last));
        let touch = || *last.lock().unwrap_or_else(PoisonError::into_inner) = Instant::now();
        let why = |what: String| {
            if self.stop.as_ref().is_some_and(|stop| stop.load(Ordering::SeqCst)) {
                format!("{what}: the download was stopped (the engine stopped)")
            } else if last.lock().unwrap_or_else(PoisonError::into_inner).elapsed() >= self.stall {
                format!(
                    "{what}: no data came for {} s; fetch again to resume",
                    self.stall.as_secs()
                )
            } else {
                what
            }
        };
        let mut redirects = 0;
        loop {
            if !at.starts_with("https://") {
                return Err(format!("{} is not https", transport.redacted(&at)));
            }
            let mut headers = Vec::new();
            if offset > 0 {
                headers.push(("Range".to_string(), format!("bytes={offset}-")));
            }
            touch();
            let answer = transport
                .get(Get {
                    url: at.clone(),
                    headers,
                    timeout: FILE_TIMEOUT,
                    abort: Arc::clone(&abort),
                })
                .map_err(why)?;
            match answer.status {
                206 if range_start(&answer.headers) != Some(offset) => {
                    // a range other than the one asked for: ask again for the whole file, once
                    if offset == 0 {
                        return Err(format!(
                            "{} answered with a part that is not the file's start",
                            transport.redacted(&at)
                        ));
                    }
                    offset = 0;
                }
                200 | 206 => {
                    sink.begin(if answer.status == 206 { offset } else { 0 })
                        .map_err(|error| error.to_string())?;
                    let mut reader = answer.reader;
                    let mut buffer = vec![0u8; 256 * 1024];
                    loop {
                        if abort() {
                            return Err(why(format!("{} stopped", transport.redacted(&at))));
                        }
                        let read = reader
                            .read(&mut buffer)
                            .map_err(|error| why(format!("{} stopped: {error}", transport.redacted(&at))))?;
                        if read == 0 {
                            return Ok(());
                        }
                        touch();
                        sink.write(&buffer[..read]).map_err(|error| error.to_string())?;
                    }
                }
                301 | 302 | 303 | 307 | 308 => {
                    let location = answer
                        .headers
                        .iter()
                        .find(|(name, _)| name.eq_ignore_ascii_case("location"))
                        .map(|(_, value)| value.trim().to_string())
                        .ok_or_else(|| format!("{} redirected with no Location", transport.redacted(&at)))?;
                    redirects += 1;
                    if redirects > MAX_REDIRECTS {
                        return Err(format!(
                            "{} redirected more than {MAX_REDIRECTS} times",
                            transport.redacted(url)
                        ));
                    }
                    at = joined(&at, &location)?;
                }
                status => {
                    return Err(format!(
                        "{} answered {status} {}",
                        transport.redacted(&at),
                        transport.reason(status)
                    ))
                }
            }
        }
    }
}

#[cfg(test)]
#[path = "download_tests.rs"]
mod tests;
