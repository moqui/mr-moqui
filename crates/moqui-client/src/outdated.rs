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

//! An app older than its server takes (MASVS-CODE-2, docs/security/proofs/clients/README.md): the server's
//! `client-pages@oldest-client` names the oldest version, empty for every one. The server refuses an older app's requests by
//! the version in its `User-Agent` (426 with the oldest version in a header; `crates/moqui-host/src/oldest_client.rs`), and
//! says the version in its client config (`server.oldestClient`), which the app keeps to by itself, so a proxy in between
//! that drops the `User-Agent` changes nothing for an app as we make it.
//!
//! A refused request fails here as one to a server out of reach does: what waits in the outbox stays there, the drafts and
//! the offline store too, and all goes on once the app is updated or the server takes this version again. The shell shows
//! that the app must be updated.

use moqui_lib::remote_login::OLDEST_CLIENT_HEADER;
use semver::Version;

/// This app's version, of this crate: the workspace's, which the apps' crates share.
pub const VERSION: &str = env!("CARGO_PKG_VERSION");

/// What every request and socket of the crate says it is, which the server compares with the oldest version it takes.
pub(crate) const USER_AGENT: &str = concat!("moqui-client/", env!("CARGO_PKG_VERSION"));

/// Whether an app of version `app` is older than `oldest`; never for a text that is no version.
#[must_use]
pub fn older(app: &str, oldest: &str) -> bool {
    match (Version::parse(app.trim()), Version::parse(oldest.trim())) {
        (Ok(app), Ok(oldest)) => app < oldest,
        _ => false,
    }
}

/// The oldest version a server's client config says it takes, when this app is older; none when it takes this one.
#[must_use]
pub fn by_config(config: &serde_json::Value) -> Option<String> {
    config
        .pointer("/server/oldestClient")
        .and_then(serde_json::Value::as_str)
        .map(str::trim)
        .filter(|oldest| older(VERSION, oldest))
        .map(str::to_string)
}

/// The oldest version a server takes by its refusal of this app; none for any other answer, another 426 among them.
pub(crate) fn by_refusal(response: &reqwest::blocking::Response) -> Option<String> {
    if response.status().as_u16() != 426 {
        return None;
    }
    let oldest = response.headers().get(OLDEST_CLIENT_HEADER)?.to_str().ok()?.trim();
    Version::parse(oldest).ok().map(|oldest| oldest.to_string())
}

/// What the person is told.
#[must_use]
pub fn message(oldest: &str) -> String {
    format!(
        "This app is version {VERSION}, and the server takes {oldest} or newer: update the app. What it keeps on this \
         device stays."
    )
}

#[cfg(test)]
#[path = "outdated_tests.rs"]
mod tests;
