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

//! The rules of a web tab (plans/archive/Autofill-Tools.md §3.2): what its frames may ask for, where its page may go, and
//! what an address the user typed is. Pure, so each is tested by table.

use std::net::IpAddr;

use tauri::Url;

/// Whether a web tab's frame, or a service worker of its site, may make a request to `url` (any request: a navigation,
/// a subresource, a fetch). The address is checked as it is written. The rule is the same for a WebSocket's (`ws:`,
/// `wss:`); whether Chromium asks for one here is not known, so the node's own sign-in is what stands before its
/// sockets. The app's own origins are out of reach: no `*.localhost` name (the app's schemes, `tauri.localhost`, the dev
/// server's name), and none of the ports the app's node listens on (`node_ports`, [`super::node_ports`]) at any address
/// that is this computer's own ([`own_computer`]). The web's own schemes pass; `file:`, `chrome:` and the like do not.
/// A DNS name is not looked up here: Chromium asks before a page of the web reaches a name at a local address, which a
/// tab refuses ([`super::site::decide`]).
pub(crate) fn request_allowed(url: &Url, node_ports: &[u16]) -> bool {
    match url.scheme() {
        "http" | "https" | "ws" | "wss" => {}
        "data" | "blob" => return true,
        "about" => return url.as_str() == "about:blank",
        _ => return false,
    }
    let Some(host) = url.host_str() else {
        return false;
    };
    let host = host.trim_end_matches('.').to_ascii_lowercase();
    // a name under localhost is the app's: its schemes' hosts and tauri.localhost
    if host.ends_with(".localhost") {
        return false;
    }
    // localhost itself, or a loopback address, is a developer's own server, but not the node's
    !(own_computer(&host)
        && url
            .port_or_known_default()
            .is_some_and(|port| node_ports.contains(&port)))
}

/// Whether `host` (a URL's, in lower case) is this computer by its loopback: `localhost`, a loopback address, one
/// written as IPv6 (`::ffff:127.0.0.1`), or the unspecified address, which a connection takes to the loopback.
fn own_computer(host: &str) -> bool {
    host == "localhost"
        || host
            .trim_start_matches('[')
            .trim_end_matches(']')
            .parse::<IpAddr>()
            .is_ok_and(|ip| {
                let ip = ip.to_canonical();
                ip.is_loopback() || ip.is_unspecified()
            })
}

/// Where a web tab's page goes when it navigates its main frame.
#[derive(Debug, PartialEq, Eq)]
pub(crate) enum TabGoes {
    /// The web.
    Here,
    /// A `mailto:`, `tel:` or `sip:` link: the app's Compose or Dialer, as from the OS.
    App,
    /// Anything else: nowhere.
    Nowhere,
}

pub(crate) fn tab_goes(url: &Url, node_ports: &[u16]) -> TabGoes {
    match url.scheme() {
        "http" | "https" if request_allowed(url, node_ports) => TabGoes::Here,
        "about" if url.as_str() == "about:blank" => TabGoes::Here,
        "mailto" | "tel" | "sip" => TabGoes::App,
        _ => TabGoes::Nowhere,
    }
}

/// The URL an address typed in the chrome names: `http(s)://` as typed, else a host (with a dot, or `localhost`)
/// with an optional port and path, on https (http for a loopback name or address). Text with spaces, or no host, is
/// no address: the chrome sends nothing to a search engine.
pub(crate) fn address(text: &str) -> Option<Url> {
    let text = text.trim();
    if text.is_empty() || text.chars().any(char::is_whitespace) {
        return None;
    }
    let lower = text.to_ascii_lowercase();
    if lower.starts_with("http://") || lower.starts_with("https://") {
        return Url::parse(text).ok().filter(|url| url.host_str().is_some());
    }
    if text.contains("://") || lower.starts_with("about:") || lower.starts_with("javascript:") {
        return None;
    }
    let host = text.split(['/', '?', '#']).next().unwrap_or("");
    let name = host.rsplit_once(':').map_or(host, |(name, port)| {
        if port.chars().all(|c| c.is_ascii_digit()) {
            name
        } else {
            host
        }
    });
    let name = name.to_ascii_lowercase();
    let loopback =
        name == "localhost" || name.ends_with(".localhost") || name.parse::<IpAddr>().is_ok_and(|ip| ip.is_loopback());
    if !loopback && !name.contains('.') {
        return None;
    }
    let scheme = if loopback { "http" } else { "https" };
    Url::parse(&format!("{scheme}://{text}"))
        .ok()
        .filter(|url| url.host_str().is_some())
}

/// The folder name of a web profile: a direct child of the runtime's cache folder (§9 item 4), `web-` and the
/// profile's id with anything but ASCII letters, digits, `-` and `_` made `_`.
pub(crate) fn profile_dir(id: &str) -> String {
    let safe: String = id
        .chars()
        .map(|c| {
            if c.is_ascii_alphanumeric() || c == '-' || c == '_' {
                c
            } else {
                '_'
            }
        })
        .collect();
    format!("web-{safe}")
}
