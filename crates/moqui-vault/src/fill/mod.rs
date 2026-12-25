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

//! The fill rules (plans/archive/Autofill-Tools.md §3.4): which vault items may be filled into a frame, from the top
//! document's URL, the frame's and the items' URIs with their match modes. No network and no UI: the desktop host, the
//! Android autofill service and an extension run the same rules. Feature `fill`; not in the browser module.
//!
//! - A URI's mode is `domain` (the registrable domain by the Public Suffix List, the default), `host`, `origin`,
//!   `prefix` (the origin and a path that starts the frame's) or `never`. An IP address or a single-label host has no
//!   domain, so `domain` is its exact host.
//! - https only, but for an item URI on `http` with the `origin` mode, on exactly that origin, which is answered as
//!   insecure (a router, a device on the LAN).
//! - A frame of another site than its top document gets no sign-in ([`sign_in`]); a card may go to one, named as
//!   such ([`card`]).
//! - The host passes the origins Chromium (or the OS) reports, never what the page says, reads them again just before
//!   it fills, and fills only on the person's act.

pub mod app;
pub mod site;
pub mod suffix;

pub use site::Site;

/// How one of an item's URIs is matched.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum Match {
    /// The registrable domain (`example.co.uk` for `login.example.co.uk`).
    #[default]
    Domain,
    /// The exact host, any port.
    Host,
    /// Scheme, host and port.
    Origin,
    /// The origin, and a path the frame's starts with.
    Prefix,
    /// Never: kept for the record (an old site) and not offered.
    Never,
}

impl Match {
    /// The mode's name as an item stores it, or `None` for one this does not know.
    pub fn parse(name: &str) -> Option<Self> {
        match name.trim() {
            "" | "domain" => Some(Self::Domain),
            "host" => Some(Self::Host),
            "origin" => Some(Self::Origin),
            "prefix" => Some(Self::Prefix),
            "never" => Some(Self::Never),
            _ => None,
        }
    }

    pub fn as_str(self) -> &'static str {
        match self {
            Self::Domain => "domain",
            Self::Host => "host",
            Self::Origin => "origin",
            Self::Prefix => "prefix",
            Self::Never => "never",
        }
    }
}

/// One of an item's URIs with its mode.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct ItemUri {
    pub uri: String,
    pub mode: Match,
}

impl ItemUri {
    pub fn new(uri: impl Into<String>, mode: Match) -> Self {
        Self { uri: uri.into(), mode }
    }
}

/// An item that may be filled, best first.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Candidate {
    /// The item's index in the list asked about.
    pub item: usize,
    /// The item's own URI that matched (what a use event records, never the page's URL).
    pub uri: String,
    /// 0 for an origin or prefix match, 1 for the host, 2 for the domain.
    pub rank: u8,
    /// An `http` origin, or a page whose browser did not say its scheme: the picker warns.
    pub insecure: bool,
}

/// Where a card may go: an https frame; `cross_site` when the frame's site is not the top document's (a payment
/// provider's frame), which the picker names with both sites before it fills.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct CardFrame {
    pub top: Site,
    pub frame: Site,
    pub cross_site: bool,
}

/// The site a host belongs to: its registrable domain, or the host itself when it has none (an IP address, one
/// label, a public suffix).
pub fn site_key(site: &Site) -> &str {
    if site.is_literal() {
        return &site.host;
    }
    suffix::registrable_domain(&site.host).unwrap_or(&site.host)
}

/// Whether two origins are the same site: the same scheme and [`site_key`].
pub fn same_site(a: &Site, b: &Site) -> bool {
    a.scheme == b.scheme && site_key(a) == site_key(b)
}

/// The sign-in items that may be filled into the frame at `frame_url` of the document at `top_url`, best first (by
/// rank, then the order given). `items` holds each item's URIs. None when the frame is not the top document's site,
/// or is not https and no item names its `http` origin.
pub fn sign_in(top_url: &str, frame_url: &str, items: &[Vec<ItemUri>]) -> Vec<Candidate> {
    let (Some((top, _)), Some((frame, path))) = (site::parse(top_url), site::parse(frame_url)) else {
        return Vec::new();
    };
    if !same_site(&top, &frame) {
        return Vec::new();
    }
    let mut found: Vec<Candidate> = items
        .iter()
        .enumerate()
        .filter_map(|(item, uris)| {
            uris.iter()
                .filter_map(|uri| matches(uri, &frame, &path).map(|(rank, insecure)| (rank, insecure, &uri.uri)))
                .min_by_key(|(rank, _, _)| *rank)
                .map(|(rank, insecure, uri)| Candidate {
                    item,
                    uri: uri.clone(),
                    rank,
                    insecure,
                })
        })
        .collect();
    found.sort_by_key(|candidate| (candidate.rank, candidate.item));
    found
}

/// Whether a card may be filled into the frame at `frame_url` of `top_url`: only an https frame under an https top.
pub fn card(top_url: &str, frame_url: &str) -> Option<CardFrame> {
    let (top, _) = site::parse(top_url)?;
    let (frame, _) = site::parse(frame_url)?;
    if top.scheme != "https" || frame.scheme != "https" {
        return None;
    }
    let cross_site = !same_site(&top, &frame);
    Some(CardFrame { top, frame, cross_site })
}

/// Whether a page at `origin_url` may use the relying party id `rp_id` (WebAuthn, "relying party identifier"): the
/// page's host itself, or a parent domain of it that is not a public suffix; on https, or http on `localhost` (as
/// browsers allow for development). Never an IP address. The host takes the origin from the browser, never the page
/// (plans/archive/Autofill-Tools.md §3.13).
pub fn rp_id_valid(origin_url: &str, rp_id: &str) -> bool {
    let Some((page, _)) = site::parse(origin_url) else {
        return false;
    };
    let Some(rp) = site::ascii_host(rp_id) else {
        return false;
    };
    let secure = page.scheme == "https" || (page.scheme == "http" && page.host == "localhost");
    if !secure || site::is_ip(&page.host) || site::is_ip(&rp) {
        return false;
    }
    if page.host == rp {
        return true;
    }
    page.host.ends_with(&format!(".{rp}")) && suffix::registrable_domain(&rp).is_some()
}

/// Whether one URI of an item matches the frame: its rank and whether the origin is `http`.
pub fn matches(uri: &ItemUri, frame: &Site, frame_path: &str) -> Option<(u8, bool)> {
    if uri.mode == Match::Never {
        return None;
    }
    let (item, item_path) = site::parse_item(&uri.uri)?;
    if item.scheme != "http" && item.scheme != "https" {
        return None;
    }
    if frame.scheme == "http" {
        return (uri.mode == Match::Origin && item == *frame).then_some((0, true));
    }
    if frame.scheme != "https" {
        return None;
    }
    let same_origin = item.scheme == "https" && item == *frame;
    match uri.mode {
        Match::Origin => same_origin.then_some((0, false)),
        Match::Prefix => (same_origin && frame_path.starts_with(&item_path)).then_some((0, false)),
        Match::Host => (item.host == frame.host).then_some((1, false)),
        Match::Domain if frame.is_literal() || item.is_literal() => (item.host == frame.host).then_some((1, false)),
        Match::Domain => (site_key(&item) == site_key(frame)).then_some((2, false)),
        Match::Never => None,
    }
}

/// An item's `uris` as its body stores them: each a string (the `domain` mode) or `{"uri", "match"}`. An entry with a
/// mode this does not know is left out, so it fills nowhere.
#[cfg(feature = "json")]
pub fn item_uris(uris: &serde_json::Value) -> Vec<ItemUri> {
    let Some(list) = uris.as_array() else {
        return Vec::new();
    };
    list.iter()
        .filter_map(|entry| match entry {
            serde_json::Value::String(uri) => Some(ItemUri::new(uri.as_str(), Match::Domain)),
            serde_json::Value::Object(fields) => {
                let uri = fields.get("uri")?.as_str()?;
                let mode = match fields.get("match") {
                    None | Some(serde_json::Value::Null) => Match::Domain,
                    Some(mode) => Match::parse(mode.as_str()?)?,
                };
                Some(ItemUri::new(uri, mode))
            }
            _ => None,
        })
        .collect()
}

#[cfg(test)]
mod tests;
