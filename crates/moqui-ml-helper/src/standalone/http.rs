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

//! The standalone helper's HTTP client for `pull` (plans/archive/Candle-Vulkan.md §6, RH3): moqui-ml-meta's download
//! [`Transport`] on reqwest's blocking client, TLS on rustls with aws-lc checked against the OS trust store (a proxy
//! from `HTTPS_PROXY` taken as reqwest takes it). No redirect is followed here (the download follows them, https only)
//! and no header is sent but the download's `Range` (no user agent). Each wait, for an answer's head and for each read
//! of its body, is bounded by the download's stall time, so a stalled download fails and resumes at the next pull; the
//! whole exchange by the request's [`Get::timeout`] (moqui-ml-meta's `FILE_TIMEOUT`) and its abort, both looked at
//! before each read. Only `pull` makes one: `serve` never connects out (its sandbox refuses a new socket).

use std::io::Read;
use std::time::{Duration, Instant};

use moqui_ml_meta::store::download::{self, Abort, Answer, Download, Get, Transport};

/// What a connection may take to open.
const CONNECT_TIMEOUT: Duration = Duration::from_secs(30);

/// Downloads over the helper's client.
pub type HttpFetch = Download<Https>;

/// reqwest's blocking client as a download's transport.
#[derive(Debug, Clone)]
pub struct Https {
    client: reqwest::blocking::Client,
}

impl Https {
    /// A client whose waits are bounded by `stall`, trusting `roots` (DER certificates) besides the OS trust store (a
    /// test's own authority).
    ///
    /// # Errors
    ///
    /// The client was not built (a certificate that does not read, no TLS backend).
    pub fn new(stall: Duration, roots: &[Vec<u8>]) -> Result<Https, String> {
        let mut certificates = Vec::new();
        for der in roots {
            certificates.push(reqwest::Certificate::from_der(der).map_err(|error| error.to_string())?);
        }
        // no outbound address guard (moqui_lib::http): `pull`, the operator's command, from the model catalog's hosts
        let mut builder = reqwest::blocking::Client::builder()
            .redirect(reqwest::redirect::Policy::none())
            .connect_timeout(CONNECT_TIMEOUT)
            .timeout(stall);
        if !certificates.is_empty() {
            builder = builder.tls_certs_merge(certificates);
        }
        let client = builder.build().map_err(|error| error.to_string())?;
        Ok(Https { client })
    }

    /// The downloads `pull` makes: stalled after moqui-ml-meta's [`download::STALL`].
    ///
    /// # Errors
    ///
    /// As [`Https::new`].
    pub fn fetch() -> Result<HttpFetch, String> {
        Ok(Download::new(Https::new(download::STALL, &[])?))
    }
}

/// `error` and its causes, without the URL (a signed link's query), each once.
fn cause(error: reqwest::Error) -> String {
    let error = error.without_url();
    let mut text = error.to_string();
    let mut source = std::error::Error::source(&error);
    while let Some(next) = source {
        let said = next.to_string();
        if !text.contains(&said) {
            text = format!("{text}: {said}");
        }
        source = next.source();
    }
    text
}

/// An answer's body, ended once its exchange's time is up or its abort is set.
struct Bounded {
    response: reqwest::blocking::Response,
    until: Instant,
    timeout: Duration,
    abort: Abort,
}

impl Read for Bounded {
    fn read(&mut self, buffer: &mut [u8]) -> std::io::Result<usize> {
        if (self.abort)() {
            return Err(std::io::Error::other("stopped"));
        }
        if Instant::now() >= self.until {
            return Err(std::io::Error::new(
                std::io::ErrorKind::TimedOut,
                format!("the download took longer than {} s", self.timeout.as_secs()),
            ));
        }
        self.response.read(buffer)
    }
}

impl Transport for Https {
    fn get(&self, get: Get) -> Result<Answer, String> {
        let until = Instant::now() + get.timeout;
        if (get.abort)() {
            return Err(format!("{}: stopped", self.redacted(&get.url)));
        }
        let mut request = self.client.get(&get.url);
        for (name, value) in &get.headers {
            request = request.header(name, value);
        }
        let response = request
            .send()
            .map_err(|error| format!("{}: {}", self.redacted(&get.url), cause(error)))?;
        let headers: Vec<(String, String)> = response
            .headers()
            .iter()
            .filter_map(|(name, value)| Some((name.as_str().to_string(), value.to_str().ok()?.to_string())))
            .collect();
        Ok(Answer {
            status: response.status().as_u16(),
            headers,
            reader: Box::new(Bounded {
                response,
                until,
                timeout: get.timeout,
                abort: get.abort,
            }),
        })
    }
}
