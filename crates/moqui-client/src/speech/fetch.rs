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

//! A speech model's files fetched for the store (`moqui_ml::store::Fetch`) over this crate's HTTP client, as the
//! server's engine fetches them over its outbound client (moqui-llm's `HttpFetch`): one file at a time as a stream,
//! resumed with a `Range` request (a `206` whose `Content-Range` starts elsewhere is asked again for the whole file), a
//! redirect (Hugging Face's to its CDN) followed by hand, https only, at most [`MAX_REDIRECTS`], with no header but the
//! client's own. TLS is checked against the OS trust store as every request of the crate. A server that sends nothing
//! for [`IDLE_TIMEOUT`] ends the file's fetch (reqwest's blocking timeout bounds each wait, the answer's head and each
//! read, not the whole body), so a stalled download fails, keeping what arrived, and its Cancel takes effect.

use std::io::Read;
use std::time::Duration;

use moqui_ml::store::{Fetch, Sink};

/// The most redirects a download follows.
pub const MAX_REDIRECTS: usize = 5;
/// The longest a download waits for the server's answer or its next bytes; a download stopped by it resumes where it
/// stopped.
pub const IDLE_TIMEOUT: Duration = Duration::from_secs(60);

/// Downloads over this crate's client.
#[derive(Debug, Clone, Default)]
pub struct HttpFetch {
    /// A client in place of this crate's (tests: one that trusts the test server's authority, with a short timeout).
    client: Option<reqwest::blocking::Client>,
}

impl HttpFetch {
    /// Downloads over `client` (tests).
    #[cfg(all(test, not(target_os = "android")))]
    pub(crate) fn with_client(client: reqwest::blocking::Client) -> HttpFetch {
        HttpFetch { client: Some(client) }
    }
}

/// The first byte of a `Content-Range: bytes <first>-<last>/<size>`.
pub(crate) fn range_start(value: Option<&str>) -> Option<u64> {
    value?
        .trim()
        .strip_prefix("bytes ")?
        .split('-')
        .next()?
        .trim()
        .parse()
        .ok()
}

/// A redirect's `Location` against the URL it came from, https only.
pub(crate) fn redirected(base: &str, location: &str) -> Result<String, String> {
    let base = url::Url::parse(base).map_err(|error| format!("{base}: {error}"))?;
    let next = base
        .join(location)
        .map_err(|error| format!("the redirect to {location}: {error}"))?;
    if next.scheme() != "https" {
        return Err(format!("a redirect to {} is not https", next.host_str().unwrap_or("")));
    }
    Ok(next.to_string())
}

/// Whether a fetch's failure `message` is the server's refusal (a 4xx answer other than a timeout or too many requests),
/// which asking again would not change; a cut, a timeout or a 5xx answer is worth another try.
pub(crate) fn refused(message: &str) -> bool {
    message
        .rsplit_once(" answered ")
        .and_then(|(_, status)| status.trim().parse::<u16>().ok())
        .is_some_and(|status| (400..500).contains(&status) && status != 408 && status != 429)
}

/// A URL as a message shows it: its host only (a signed CDN link carries a token in its query).
fn shown(url: &str) -> String {
    url::Url::parse(url)
        .ok()
        .and_then(|url| url.host_str().map(str::to_string))
        .unwrap_or_default()
}

impl Fetch for HttpFetch {
    fn get(&self, url: &str, offset: u64, sink: &mut dyn Sink) -> Result<(), String> {
        let client = match &self.client {
            Some(client) => client.clone(),
            None => crate::http::client_with(IDLE_TIMEOUT).map_err(|error| error.to_string())?,
        };
        let mut at = url.to_string();
        let mut offset = offset;
        let mut redirects = 0;
        loop {
            if !at.starts_with("https://") {
                return Err(format!("{} is not https", shown(&at)));
            }
            let mut request = client.get(&at);
            if offset > 0 {
                request = request.header("Range", format!("bytes={offset}-"));
            }
            let mut response = request
                .send()
                .map_err(|error| format!("{}: {}", shown(&at), crate::http::transport(error)))?;
            let status = response.status().as_u16();
            let header = |name: &str| {
                response
                    .headers()
                    .get(name)
                    .and_then(|value| value.to_str().ok())
                    .map(str::to_string)
            };
            match status {
                206 if range_start(header("content-range").as_deref()) != Some(offset) => {
                    if offset == 0 {
                        return Err(format!(
                            "{} answered a part of the file when asked for all of it",
                            shown(&at)
                        ));
                    }
                    // a range other than the one asked for: ask again for the whole file
                    offset = 0;
                }
                200 | 206 => {
                    sink.begin(if status == 206 { offset } else { 0 })
                        .map_err(|error| error.to_string())?;
                    let mut buffer = vec![0u8; 256 * 1024];
                    loop {
                        let read = response
                            .read(&mut buffer)
                            .map_err(|error| format!("{} stopped: {error}", shown(&at)))?;
                        if read == 0 {
                            return Ok(());
                        }
                        sink.write(&buffer[..read]).map_err(|error| error.to_string())?;
                    }
                }
                301 | 302 | 303 | 307 | 308 => {
                    redirects += 1;
                    if redirects > MAX_REDIRECTS {
                        return Err(format!("{} redirected more than {MAX_REDIRECTS} times", shown(url)));
                    }
                    let location =
                        header("location").ok_or_else(|| format!("{} redirected with no Location", shown(&at)))?;
                    at = redirected(&at, &location)?;
                }
                status => return Err(format!("{} answered {status}", shown(&at))),
            }
        }
    }
}
