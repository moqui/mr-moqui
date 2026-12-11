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
//! Web links a build opens (README.md "Links to the app"): a build made with `MOQUI_ANDROID_LINK_HOSTS` (host names
//! apart by commas; none by default) is offered by Android for an http or https link to one of those hosts ("Open
//! with") and as a share target for text that holds one (MainActivity makes a shared text's link a VIEW intent). The
//! link comes as `RunEvent::Opened` (src/lib.rs). It is kept here ([`opened`]) and the server page is told
//! (`window.__moquiOpenedLink`); the page takes the links (`moquiDesktop.links`, the `opened_links` command), opens them
//! itself and then says they are done. A page that loads later takes the ones kept. The app opens nothing by itself.
//!
//! The activity is exported, so any app may send any link: only an http or https link to one of the build's hosts, on
//! the scheme's port, with no user or password, is kept, at most [`KEPT_MAX`] (the oldest goes).

// The links are Android's; they are tested on the desktop.
#![cfg_attr(not(target_os = "android"), allow(dead_code))]

use std::collections::VecDeque;
use std::sync::Mutex;

/// The build's link hosts and optional custom URI schemes (build.rs makes cargo build again when they change).
const LINK_HOSTS: Option<&str> = option_env!("MOQUI_ANDROID_LINK_HOSTS");
const LINK_SCHEMES: Option<&str> = option_env!("MOQUI_ANDROID_LINK_SCHEMES");

/// The most links kept for the page.
pub(crate) const KEPT_MAX: usize = 4;
/// The longest link taken.
pub(crate) const LINK_MAX: usize = 2048;

/// The script that tells the server page a link came.
pub(crate) const TELL_SCRIPT: &str = "window.__moquiOpenedLink && window.__moquiOpenedLink()";

static KEPT: Mutex<VecDeque<String>> = Mutex::new(VecDeque::new());

/// The host names of a `MOQUI_ANDROID_LINK_HOSTS` value: apart by commas, lower case; a name that is not one is left
/// out (the Android build refuses it).
pub(crate) fn hosts_of(given: &str) -> Vec<String> {
    let mut hosts: Vec<String> = Vec::new();
    for host in given.split(',').map(|host| host.trim().to_ascii_lowercase()) {
        if is_host_name(&host) && !hosts.contains(&host) {
            hosts.push(host);
        }
    }
    hosts
}

fn is_host_name(host: &str) -> bool {
    let labels: Vec<&str> = host.split('.').collect();
    labels.len() >= 2
        && host.len() <= 253
        && labels.iter().all(|label| {
            !label.is_empty()
                && label.len() <= 63
                && !label.starts_with('-')
                && !label.ends_with('-')
                && label
                    .bytes()
                    .all(|b| b.is_ascii_lowercase() || b.is_ascii_digit() || b == b'-')
        })
}

/// The build's link hosts.
pub(crate) fn build_hosts() -> Vec<String> {
    hosts_of(LINK_HOSTS.unwrap_or(""))
}

/// Custom URI schemes of a `MOQUI_ANDROID_LINK_SCHEMES` value: comma-separated, lower case; reserved or invalid schemes
/// are left out.
pub(crate) fn schemes_of(given: &str) -> Vec<String> {
    const RESERVED: &[&str] = &[
        "http",
        "https",
        "file",
        "content",
        "javascript",
        "data",
        "intent",
        "about",
        "blob",
        "org.moqui.mobile",
    ];
    let mut schemes: Vec<String> = Vec::new();
    for scheme in given.split(',').map(|s| s.trim().to_ascii_lowercase()) {
        if is_scheme_name(&scheme) && !RESERVED.contains(&scheme.as_str()) && !schemes.contains(&scheme) {
            schemes.push(scheme);
        }
    }
    schemes
}

fn is_scheme_name(scheme: &str) -> bool {
    let bytes = scheme.as_bytes();
    (2..=32).contains(&bytes.len())
        && bytes[0].is_ascii_lowercase()
        && bytes[1..]
            .iter()
            .all(|b| b.is_ascii_lowercase() || b.is_ascii_digit() || matches!(b, b'+' | b'.' | b'-'))
}

/// The build's custom URI schemes.
pub(crate) fn build_schemes() -> Vec<String> {
    schemes_of(LINK_SCHEMES.unwrap_or(""))
}

/// Whether `url` is a link to one of `hosts` or `schemes` the page may take.
pub(crate) fn is_page_link(url: &tauri::Url, hosts: &[String], schemes: &[String]) -> bool {
    if url.as_str().len() > LINK_MAX {
        return false;
    }
    if matches!(url.scheme(), "https" | "http") {
        return url.username().is_empty()
            && url.password().is_none()
            && url.port().is_none()
            && url
                .host_str()
                .is_some_and(|host| hosts.iter().any(|h| h.eq_ignore_ascii_case(host)));
    }
    schemes.iter().any(|s| s.eq_ignore_ascii_case(url.scheme())) && url.as_str().len() > url.scheme().len() + 1
}

/// Keeps `url` for the page, when it is a link of the build's; whether it was kept.
pub(crate) fn opened(url: &tauri::Url) -> bool {
    keep(url, &build_hosts(), &build_schemes())
}

pub(crate) fn keep(url: &tauri::Url, hosts: &[String], schemes: &[String]) -> bool {
    if !is_page_link(url, hosts, schemes) {
        return false;
    }
    let mut kept = moqui_lib::sync::lock(&KEPT);
    kept.retain(|link| link != url.as_str());
    while kept.len() >= KEPT_MAX {
        kept.pop_front();
    }
    kept.push_back(url.as_str().to_string());
    true
}

/// The links kept, oldest first, once the ones in `done` (the page opened them) are gone. A link stays until the page
/// says it is done: a page that loads again before it opened one (the answer is lost then) takes it again.
pub(crate) fn kept(done: &[String]) -> Vec<String> {
    let mut kept = moqui_lib::sync::lock(&KEPT);
    kept.retain(|link| !done.contains(link));
    kept.iter().cloned().collect()
}

#[cfg(test)]
#[path = "links_tests.rs"]
mod tests;
