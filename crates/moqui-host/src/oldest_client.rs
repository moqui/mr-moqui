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

//! The oldest mobile and desktop app this server takes, `client-pages@oldest-client` (MASVS-CODE-2,
//! docs/security/proofs/clients/README.md): empty, as shipped, takes every one. With a version set, a request whose
//! `User-Agent` says an older app (`moqui-client/<version>`, which the apps send on every request and socket) is refused
//! before any route sees it: 426 with the oldest version in `X-Moqui-Oldest-Client` and the reason as `errors`, so such an
//! app neither signs in nor syncs. The app keeps what it has, its unsent work included, and says to update.
//!
//! `/rest/logout` is still served, so an old app's sign-out revokes its key. What the header says is the app's own word: a
//! changed app can say another version or none, so this makes people update and is no access check; the key's own checks
//! are.

use std::sync::{Arc, Mutex};

use axum::body::Body;
use axum::extract::{Request, State};
use axum::http::header::{CACHE_CONTROL, CONTENT_TYPE, USER_AGENT};
use axum::middleware::Next;
use axum::response::Response;
use moqui_lib::remote_login::OLDEST_CLIENT_HEADER;
use semver::Version;

/// The setting.
pub(crate) const SETTING: &str = "client-pages@oldest-client";

/// The product the apps name themselves by in their `User-Agent` (`crates/moqui-client/src/http.rs`).
const PRODUCT: &str = "moqui-client/";

/// The path an old app is still served.
const SIGN_OUT: &str = "/rest/logout";

/// Reads the setting as it is now.
pub(crate) type Setting = Arc<dyn Fn() -> String + Send + Sync>;

/// The version a `User-Agent` says of the app, none for anything else.
fn client_version(user_agent: &str) -> Option<Version> {
    let version = user_agent.strip_prefix(PRODUCT)?.split_whitespace().next()?;
    Version::parse(version).ok()
}

/// The setting as a version: none when it is empty, or no version, which is logged once and refuses nobody.
fn oldest(setting: &str) -> Option<Version> {
    static SAID: Mutex<String> = Mutex::new(String::new());
    let setting = setting.trim();
    if setting.is_empty() {
        return None;
    }
    match Version::parse(setting) {
        Ok(version) => Some(version),
        Err(err) => {
            let mut said = moqui_lib::sync::lock(&SAID);
            if *said != setting {
                tracing::error!("{SETTING} is not a version ({setting:?}: {err}): no app is refused for its age");
                *said = setting.to_string();
            }
            None
        }
    }
}

/// Refuse a request of an app older than the setting, else pass it on.
pub(crate) async fn refuse_older(State(setting): State<Setting>, request: Request, next: Next) -> Response {
    let app = request
        .headers()
        .get(USER_AGENT)
        .and_then(|value| value.to_str().ok())
        .and_then(client_version);
    if let Some(app) = app {
        if let Some(oldest) = oldest(&setting()).filter(|oldest| app < *oldest) {
            if request.uri().path() != SIGN_OUT {
                return refusal(&app, &oldest);
            }
        }
    }
    next.run(request).await
}

/// The refusal, as JSON as `/rest` answers its errors: an app that does not know the header shows its text.
fn refusal(app: &Version, oldest: &Version) -> Response {
    let errors = format!(
        "This app is version {app}, and this server takes {oldest} or newer: update the app. What it keeps on your \
         device stays."
    );
    let body = serde_json::json!({ "errorCode": 426, "errors": errors }).to_string();
    Response::builder()
        .status(426)
        .header(CONTENT_TYPE, "application/json")
        .header(CACHE_CONTROL, "no-store")
        .header(OLDEST_CLIENT_HEADER, oldest.to_string())
        .body(Body::from(body))
        .unwrap_or_else(|_| crate::http::plain(426, "Update the app"))
}

#[cfg(test)]
#[path = "oldest_client_tests.rs"]
mod tests;
