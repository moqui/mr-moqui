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

//! The HTTP client every request of the crate goes through, and the form encoding.

use std::time::Duration;

use moqui_lib::error::Error;

/// Seconds a sign-in or config request may take before the client says the server did not answer.
const TIMEOUT_SECONDS: u64 = 60;

/// Seconds to connect: a server that drops the packets is offline soon, so the shell opens on its cache.
pub(crate) const CONNECT_SECONDS: u64 = 10;

/// Seconds an unused connection stays in the pool.
pub(crate) const POOL_IDLE_SECONDS: u64 = 30;
/// Seconds between HTTP/2 pings, and how long a ping waits for its answer. One connection to a host carries all its
/// requests, so a connection that died with a network change (a VPN or Wi-Fi switch) must close by itself, or each
/// later request waits on it for its whole timeout (minutes for the proxy) until the app is restarted.
pub(crate) const PING_SECONDS: u64 = 5;
/// Seconds of silence before a TCP keep-alive probe, and between probes, and how many probes go unanswered before the
/// connection closes: the same for an HTTP/1.1 connection.
pub(crate) const PROBE_SECONDS: u64 = 5;
pub(crate) const PROBE_RETRIES: u32 = 3;

/// A client with no redirects (the proxy hands them to the page), no cookie store (the key is the session) and no
/// `Origin` (the server's origin checks pass a request without one).
pub(crate) fn client() -> Result<reqwest::blocking::Client, Error> {
    client_with(Duration::from_secs(TIMEOUT_SECONDS))
}

/// [`client`] with another timeout for the whole request, its body read included.
pub(crate) fn client_with(timeout: Duration) -> Result<reqwest::blocking::Client, Error> {
    // no outbound address guard (moqui_lib::http): the app on the user's device, to the server they signed in to
    reqwest::blocking::Client::builder()
        .tls_backend_preconfigured(crate::pins::tls_config(&[b"h2", b"http/1.1"])?)
        .redirect(reqwest::redirect::Policy::none())
        .timeout(timeout)
        .connect_timeout(Duration::from_secs(CONNECT_SECONDS))
        .pool_idle_timeout(Duration::from_secs(POOL_IDLE_SECONDS))
        .tcp_keepalive(Duration::from_secs(PROBE_SECONDS))
        .tcp_keepalive_interval(Duration::from_secs(PROBE_SECONDS))
        .tcp_keepalive_retries(PROBE_RETRIES)
        .http2_keep_alive_interval(Duration::from_secs(PING_SECONDS))
        .http2_keep_alive_timeout(Duration::from_secs(PING_SECONDS))
        .http2_keep_alive_while_idle(true)
        .user_agent(crate::outdated::USER_AGENT)
        .build()
        .map_err(|err| Error::new(format!("HTTP client: {err}")))
}

pub(crate) use moqui_lib::remote_login::{form_body, reason};

/// Why a body could not be read, as [`transport`] says it.
pub(crate) fn reading(err: std::io::Error) -> String {
    let kind = err.to_string();
    match err.into_inner().map(|inner| inner.downcast::<reqwest::Error>()) {
        Some(Ok(inner)) => transport(*inner),
        Some(Err(other)) => other.to_string(),
        None => kind,
    }
}

/// A transport error as text, with no URL, and its causes, which reqwest's own text leaves out. reqwest names the URL
/// whole in its text, the query and a token in the path (a share link) included, and the apps log what fails, which
/// on the phone is logcat (plans/archive/Security-Review.md SEC-CLI-112).
pub(crate) fn transport(err: reqwest::Error) -> String {
    let err = err.without_url();
    let mut text = err.to_string();
    let mut source = std::error::Error::source(&err);
    while let Some(cause) = source {
        let cause_text = cause.to_string();
        if !text.ends_with(&cause_text) {
            text.push_str(": ");
            text.push_str(&cause_text);
        }
        source = cause.source();
    }
    text
}
