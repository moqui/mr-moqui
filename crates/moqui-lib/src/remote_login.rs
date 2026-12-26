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

//! The client side of a remote server's password sign-in for a login key, with the second factor's code: the REST
//! `login` with `createLoginKey=true` (and a `deviceName` for a key in the user's device list), its answer decoded,
//! and `sendOtp` in the session a pre-authenticating `login` opened, with its cookie and CSRF token. `moqui tui
//! --server` (`moqui-host`'s `tui_remote`) and the desktop and mobile client (`moqui-client`'s `login`) both sign in
//! through it, each with its own HTTP client and so its own TLS policy, and each keeps the key its own way.
//!
//! The answer's decoding needs no HTTP; the requests are under the `http` feature, on a caller's
//! `reqwest::blocking::Client`.

use crate::error::Error;

/// What a sign-in came to.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum SignIn {
    /// Signed in: the key for the `login_key` header.
    Key(String),
    /// The account needs a second factor: ask for its code (and offer to send one), then sign in again with it.
    Code(CodeAsk),
}

/// The second factor the server asks for: why (the kinds of code, or that the one given was not valid), and the
/// factors a code can be sent to.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct CodeAsk {
    /// What to show.
    pub text: String,
    /// Factors the server can send a code to (email, SMS).
    pub sendable: Vec<Sendable>,
}

/// A factor the server sends a code to: its id, and what to show (the masked address or number).
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct Sendable {
    pub id: String,
    pub label: String,
}

/// The refusal of a sign-in the server answered as done but with no key: a client that keeps only the key cannot
/// stay signed in, so it is an error and not a session.
pub const NO_KEY: &str = "the server signed in but made no login key";

/// The header of a server's refusal (426) of an app older than it takes (`client-pages@oldest-client`): the oldest
/// version it takes. The app tells that refusal by it, from any other 426 a proxy may answer.
pub const OLDEST_CLIENT_HEADER: &str = "x-moqui-oldest-client";

/// A sign-in's request that reached no server (no network, a wrong address, a server that is down, no connection in
/// time): the transport's own text says neither, and the apps show this to the person signing in (the Android app's
/// first open with no network, plans/Mobile-Desktop-Exit-Checks.md MD6 check 2). The request's URL follows it, as it
/// follows each of these texts.
pub const UNREACHABLE: &str =
    "The server could not be reached: check this device's connection and the server's address";

/// A sign-in's request to a server whose certificate this device does not trust (signed by no authority it trusts,
/// expired, or for another name): the connection is not the problem.
pub const UNTRUSTED: &str =
    "The server's certificate is not trusted by this device: check the server's address, or ask its administrator";

/// A server whose certificate an authority signed, but whose key is not one the app was built for (moqui-client's
/// `pins`): something between the two may read the connection, or the server changed its key without the app's knowing.
pub const WRONG_KEY: &str =
    "The server's key is not one this app was built for, so nothing was sent: something may be \
    between this device and the server. Try another network; if it stays so, ask who gave you the app for a newer one";

/// An app whose pin of its server's key does not hold together, so it connects to no server the pin may be for.
pub const BAD_PIN: &str =
    "This app's pin of its server's key is not set right, so it does not connect: ask who gave you the app for another";

/// A sign-in's request whose secure connection failed for another reason than the certificate (no common protocol, a
/// server that does not speak TLS on that port).
pub const NOT_SECURE: &str = "The secure connection to the server failed: check the server's address";

/// A sign-in's request that was sent and got no answer in time: the server was reached, so it may be busy.
pub const NO_ANSWER: &str = "The server did not answer in time: try again";

/// The answer of `/rest/login` (its status and JSON, `null` when it is not JSON) as a [`SignIn`]. `code_given` says a
/// code went with the password, so a second ask means it was not valid.
///
/// # Errors
///
/// Returns the server's reason for a refused sign-in, or [`NO_KEY`] for a sign-in with no key.
pub fn signed_in(status: u16, value: &serde_json::Value, code_given: bool) -> Result<SignIn, Error> {
    if status < 400 && value.get("loggedIn").and_then(serde_json::Value::as_bool) == Some(true) {
        let key = value.get("loginKey").and_then(serde_json::Value::as_str).unwrap_or("");
        if key.is_empty() {
            return Err(Error::new(NO_KEY));
        }
        return Ok(SignIn::Key(key.to_string()));
    }
    if status < 400 && value.get("secondFactorRequired").and_then(serde_json::Value::as_bool) == Some(true) {
        return Ok(SignIn::Code(code_ask(value, code_given)));
    }
    Err(Error::new(reason(value, status)))
}

/// The text of an error answer: `errors`, `error` or `message`, else the status.
#[must_use]
pub fn reason(value: &serde_json::Value, status: u16) -> String {
    ["errors", "error", "message"]
        .iter()
        .find_map(|name| value.get(*name).and_then(serde_json::Value::as_str))
        .filter(|text| !text.is_empty())
        .map_or_else(|| format!("HTTP {status}"), str::to_string)
}

/// The factor info `/rest/login` answers for an account that needs a code.
fn code_ask(value: &serde_json::Value, code_given: bool) -> CodeAsk {
    let kinds: Vec<&str> = value
        .get("factorTypeDescriptions")
        .and_then(serde_json::Value::as_array)
        .map(|list| list.iter().filter_map(serde_json::Value::as_str).collect())
        .unwrap_or_default();
    let sendable = value
        .get("sendableFactors")
        .and_then(serde_json::Value::as_array)
        .map(|list| {
            list.iter()
                .filter_map(|factor| {
                    let id = factor.get("factorId").and_then(serde_json::Value::as_str)?;
                    let label = factor
                        .get("factorOption")
                        .and_then(serde_json::Value::as_str)
                        .filter(|text| !text.is_empty())
                        .unwrap_or(id);
                    Some(Sendable {
                        id: id.to_string(),
                        label: label.to_string(),
                    })
                })
                .collect()
        })
        .unwrap_or_default();
    let text = if code_given {
        "Authentication code is not valid".to_string()
    } else if kinds.is_empty() {
        "Enter the authentication code".to_string()
    } else {
        format!("Enter the authentication code ({})", kinds.join(", "))
    };
    CodeAsk { text, sendable }
}

/// Whether a `sendOtp` answer was a refusal: its `errors` or `error` text, else the status of a failed request.
#[must_use]
pub fn send_refusal(status: u16, value: &serde_json::Value) -> Option<String> {
    let errors = ["errors", "error"]
        .iter()
        .find_map(|name| value.get(*name).and_then(serde_json::Value::as_str))
        .filter(|text| !text.is_empty());
    match errors {
        Some(text) => Some(text.to_string()),
        None if status >= 400 => Some(format!("HTTP {status}")),
        None => None,
    }
}

#[cfg(feature = "http")]
pub use self::requests::{form_body, post_form, send_code, sign_in};

#[cfg(feature = "http")]
mod requests {
    use std::collections::BTreeMap;
    use std::sync::Mutex;

    use super::{send_refusal, signed_in, SignIn, BAD_PIN, NOT_SECURE, NO_ANSWER, UNREACHABLE, UNTRUSTED, WRONG_KEY};
    use crate::error::Error;

    /// A request that got no answer as an error, with the URL: [`tls_failure`]'s text for a TLS failure
    /// (reqwest counts a handshake as connecting), [`UNREACHABLE`] when no connection was made (in time),
    /// [`NO_ANSWER`] when one was and the answer did not come in time, else the transport's own text.
    fn not_answered(url: &str, err: &reqwest::Error) -> Error {
        let what = match tls_failure(err) {
            Some(what) => what,
            None if err.is_connect() => UNREACHABLE,
            None if err.is_timeout() => NO_ANSWER,
            None => return Error::new(format!("{url}: {err}")),
        };
        Error::new(format!("{what} ({url})"))
    }

    /// What to say of a TLS failure in `err`'s cause chain: [`WRONG_KEY`] or [`BAD_PIN`] for a key pin's refusal,
    /// [`UNTRUSTED`] for another refusal of the peer's certificate, [`NOT_SECURE`] for another failure, none for no TLS
    /// failure. rustls's error, alone or inside an I/O error, else the chain's words.
    fn tls_failure(err: &reqwest::Error) -> Option<&'static str> {
        let mut found = None;
        let mut source = std::error::Error::source(err);
        while let Some(cause) = source {
            let rustls = cause.downcast_ref::<rustls::Error>().or_else(|| {
                cause
                    .downcast_ref::<std::io::Error>()
                    .and_then(|io| io.get_ref())
                    .and_then(|inner| inner.downcast_ref::<rustls::Error>())
            });
            if let Some(rustls) = rustls {
                return Some(match rustls {
                    rustls::Error::InvalidCertificate(_) => pin_refusal(&rustls.to_string()).unwrap_or(UNTRUSTED),
                    _ => NOT_SECURE,
                });
            }
            let text = cause.to_string();
            if let Some(refusal) = pin_refusal(&text) {
                return Some(refusal);
            }
            let text = text.to_ascii_lowercase();
            if text.contains("certificate") {
                found = Some(UNTRUSTED);
            } else if found.is_none() && (text.contains("tls") || text.contains("handshake")) {
                found = Some(NOT_SECURE);
            }
            source = cause.source();
        }
        found
    }

    /// The text of a key pin's refusal that an error's text has in it (rustls gives another crate's reason as it was
    /// written).
    fn pin_refusal(text: &str) -> Option<&'static str> {
        [WRONG_KEY, BAD_PIN].into_iter().find(|refusal| text.contains(refusal))
    }

    /// Sign in to `base` (`https://host:port[/path]`, no trailing slash) as `username`. With `device` the key is that
    /// device's, shown in the user's device list, where the user can revoke it; `code` is the second factor's, or
    /// empty.
    ///
    /// # Errors
    ///
    /// Returns the server's reason for a refused sign-in, [`super::NO_KEY`] for a sign-in with no key, or the
    /// transport's error for a server that did not answer.
    pub fn sign_in(
        http: &reqwest::blocking::Client,
        base: &str,
        username: &str,
        password: &str,
        code: &str,
        device: Option<&str>,
    ) -> Result<SignIn, Error> {
        let mut form = vec![
            ("username", username),
            ("password", password),
            ("createLoginKey", "true"),
        ];
        if let Some(device) = device.filter(|device| !device.is_empty()) {
            form.push(("deviceName", device));
        }
        if !code.is_empty() {
            form.push(("code", code));
        }
        // a code that was sent is good only in the session that asked for it, so it is posted there
        let sent_in = if code.is_empty() {
            None
        } else {
            code_session(base, username)
        };
        let headers: Vec<(&str, &str)> = sent_in.iter().map(|cookie| ("Cookie", cookie.as_str())).collect();
        let answer = post(http, &format!("{base}/rest/login"), &form, &headers)?;
        let signed = signed_in(answer.status, &answer.value, !code.is_empty());
        match (&signed, sent_in) {
            (Ok(SignIn::Key(_)), _) => keep_code_session(base, username, None),
            // a password that was right moved the session to a new id: the next try goes there
            (_, Some(cookie)) => keep_code_session(base, username, Some(with_cookies(&cookie, &answer.cookies))),
            _ => {}
        }
        signed
    }

    /// The cookies of the sessions codes were sent in, by server and username, until the sign-in: `send_code` and
    /// `sign_in` are two calls of a dialog that keeps nothing between them, and a code sent for one session is refused
    /// in another.
    static CODE_SESSIONS: Mutex<BTreeMap<(String, String), String>> = Mutex::new(BTreeMap::new());

    fn code_session(base: &str, username: &str) -> Option<String> {
        crate::sync::lock(&CODE_SESSIONS)
            .get(&(base.to_string(), username.to_string()))
            .cloned()
    }

    fn keep_code_session(base: &str, username: &str, cookie: Option<String>) {
        let key = (base.to_string(), username.to_string());
        let mut kept = crate::sync::lock(&CODE_SESSIONS);
        match cookie {
            Some(cookie) => kept.insert(key, cookie),
            None => kept.remove(&key),
        };
    }

    /// The `Cookie` header `cookie` with what an answer set: each named cookie once, its newest value.
    fn with_cookies(cookie: &str, set: &str) -> String {
        let mut values: BTreeMap<&str, &str> = BTreeMap::new();
        for pair in cookie.split("; ").chain(set.split("; ")) {
            if let Some((name, value)) = pair.split_once('=') {
                values.insert(name, value);
            }
        }
        values
            .iter()
            .map(|(name, value)| format!("{name}={value}"))
            .collect::<Vec<_>>()
            .join("; ")
    }

    /// Have the server send a code to `factor`: `/rest/login` to pre-authenticate, then `sendOtp` in that session,
    /// with its cookie and its CSRF token. The session is kept for the [`sign_in`] the code is entered in.
    ///
    /// # Errors
    ///
    /// Returns the server's reason, or the transport's error.
    pub fn send_code(
        http: &reqwest::blocking::Client,
        base: &str,
        username: &str,
        password: &str,
        factor: &str,
    ) -> Result<(), Error> {
        let login = post(
            http,
            &format!("{base}/rest/login"),
            &[("username", username), ("password", password)],
            &[],
        )?;
        if login.status >= 400 {
            return Err(Error::new(format!("HTTP {}", login.status)));
        }
        let (status, value) = post_form(
            http,
            &format!("{base}/rest/sendOtp"),
            &[("factorId", factor)],
            &[
                ("Cookie", login.cookies.as_str()),
                ("X-CSRF-Token", login.token.as_str()),
            ],
        )?;
        match send_refusal(status, &value) {
            Some(text) => Err(Error::new(text)),
            None => {
                keep_code_session(base, username, Some(login.cookies));
                Ok(())
            }
        }
    }

    /// POST a form for JSON, with `headers` added: the status and the body, `null` when it is not JSON.
    ///
    /// # Errors
    ///
    /// Returns the transport's error, with the url.
    pub fn post_form(
        http: &reqwest::blocking::Client,
        url: &str,
        form: &[(&str, &str)],
        headers: &[(&str, &str)],
    ) -> Result<(u16, serde_json::Value), Error> {
        post(http, url, form, headers).map(|answer| (answer.status, answer.value))
    }

    /// An answer: its status, its body as JSON (`null` when it is not), the cookies it set as a `Cookie` header holds
    /// them, and its CSRF token.
    struct Answer {
        status: u16,
        value: serde_json::Value,
        cookies: String,
        token: String,
    }

    fn post(
        http: &reqwest::blocking::Client,
        url: &str,
        form: &[(&str, &str)],
        headers: &[(&str, &str)],
    ) -> Result<Answer, Error> {
        let mut request = http
            .post(url)
            .header("Accept", "application/json")
            .header("Content-Type", "application/x-www-form-urlencoded");
        for (name, value) in headers {
            request = request.header(*name, *value);
        }
        let response = request
            .body(form_body(form))
            .send()
            .map_err(|err| not_answered(url, &err))?;
        let status = response.status().as_u16();
        let cookies = response
            .headers()
            .get_all("set-cookie")
            .iter()
            .filter_map(|value| value.to_str().ok())
            .filter_map(|cookie| cookie.split(';').next())
            .collect::<Vec<_>>()
            .join("; ");
        let token = response
            .headers()
            .get("x-csrf-token")
            .and_then(|value| value.to_str().ok())
            .unwrap_or("")
            .to_string();
        let value = serde_json::from_str(&response.text().unwrap_or_default()).unwrap_or(serde_json::Value::Null);
        Ok(Answer {
            status,
            value,
            cookies,
            token,
        })
    }

    /// `a=1&b=x%20y`, as a form posts it.
    #[must_use]
    pub fn form_body<K: AsRef<str>, V: AsRef<str>>(pairs: &[(K, V)]) -> String {
        let mut url = reqwest::Url::parse("http://form/").unwrap_or_else(|_| unreachable!("a fixed url parses"));
        url.query_pairs_mut()
            .extend_pairs(pairs.iter().map(|(key, value)| (key.as_ref(), value.as_ref())));
        url.query().unwrap_or("").to_string()
    }
}

#[cfg(test)]
#[path = "remote_login_tests.rs"]
mod tests;
