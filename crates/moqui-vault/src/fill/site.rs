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

//! A URL's site as the fill rules read it: the scheme, the host in its ASCII form (lower case, a name outside ASCII in
//! punycode, as Chromium gives it) and the port, and the path. No `url` crate: the rules need only these parts, and
//! anything they cannot read is no match.

use std::net::{Ipv4Addr, Ipv6Addr};

/// A URL's origin: the scheme, the ASCII host and the port (the scheme's default when the URL names none).
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Site {
    pub scheme: String,
    pub host: String,
    pub port: u16,
}

impl Site {
    /// The origin as text, `https://example.com` or with a port that is not the scheme's.
    pub fn origin(&self) -> String {
        if Some(self.port) == default_port(&self.scheme) {
            format!("{}://{}", self.scheme, self.host)
        } else {
            format!("{}://{}:{}", self.scheme, self.host, self.port)
        }
    }

    /// Whether the host is an IP address or a name of one label (`router`, `localhost`): such a host has no
    /// registrable domain, so it matches only by its exact host or origin.
    pub fn is_literal(&self) -> bool {
        is_ip(&self.host) || !self.host.contains('.')
    }
}

fn default_port(scheme: &str) -> Option<u16> {
    match scheme {
        "http" => Some(80),
        "https" => Some(443),
        _ => None,
    }
}

/// Whether `host` is an IPv4 address or a bracketed IPv6 one.
pub fn is_ip(host: &str) -> bool {
    host.parse::<Ipv4Addr>().is_ok()
        || host
            .strip_prefix('[')
            .and_then(|rest| rest.strip_suffix(']'))
            .is_some_and(|inner| inner.parse::<Ipv6Addr>().is_ok())
}

/// A page's or a frame's URL as Chromium reports it: its site and its path (with the query), or `None` for one with
/// no scheme and host this reads.
pub fn parse(url: &str) -> Option<(Site, String)> {
    let url = url.trim();
    let (scheme, rest) = url.split_once("://")?;
    if scheme.is_empty() || !scheme.bytes().all(|b| b.is_ascii_alphanumeric() || b"+-.".contains(&b)) {
        return None;
    }
    let scheme = scheme.to_ascii_lowercase();
    let end = rest.find(['/', '?', '#']).unwrap_or(rest.len());
    let (authority, path) = rest.split_at(end);
    let authority = authority.rsplit_once('@').map_or(authority, |(_, host)| host);
    let (host, port) = if authority.starts_with('[') {
        let close = authority.find(']')?;
        let (host, after) = authority.split_at(close + 1);
        (host, after.strip_prefix(':'))
    } else {
        match authority.rsplit_once(':') {
            Some((host, port)) => (host, Some(port)),
            None => (authority, None),
        }
    };
    let host = ascii_host(host)?;
    let port = match port {
        Some(port) if !port.is_empty() => port.parse().ok()?,
        _ => default_port(&scheme).unwrap_or(0),
    };
    let path = path.split('#').next().unwrap_or("");
    let path = if path.is_empty() || path.starts_with('?') {
        format!("/{path}")
    } else {
        path.to_string()
    };
    Some((Site { scheme, host, port }, path))
}

/// An item's URI as a person wrote it: with no scheme it is `https://` (`example.com`, as password managers read it).
pub fn parse_item(uri: &str) -> Option<(Site, String)> {
    let uri = uri.trim();
    if uri.contains("://") {
        parse(uri)
    } else {
        parse(&format!("https://{uri}"))
    }
}

/// The host in the form Chromium reports: lower case, no trailing dot, each label outside ASCII in punycode. `None`
/// for an empty host or one with a character no host name has.
pub fn ascii_host(host: &str) -> Option<String> {
    let host = host.trim().trim_end_matches('.');
    if host.is_empty() {
        return None;
    }
    if host.starts_with('[') {
        let lower = host.to_ascii_lowercase();
        return is_ip(&lower).then_some(lower);
    }
    let mut labels = Vec::new();
    for label in host.split('.') {
        let label: String = label.chars().flat_map(char::to_lowercase).collect();
        if label.is_empty() || label.len() > 255 {
            return None;
        }
        let label = if label.is_ascii() { label } else { punycode(&label)? };
        if !label
            .bytes()
            .all(|b| b.is_ascii_alphanumeric() || b == b'-' || b == b'_')
        {
            return None;
        }
        labels.push(label);
    }
    Some(labels.join("."))
}

/// A label outside ASCII as `xn--` and its punycode (RFC 3492). The list's rules and the names people type are
/// already in their normal form, so no other mapping is needed for them to meet Chromium's.
pub fn punycode(label: &str) -> Option<String> {
    const BASE: u32 = 36;
    const T_MIN: u32 = 1;
    const T_MAX: u32 = 26;
    const INITIAL_N: u32 = 128;
    const INITIAL_BIAS: u32 = 72;
    let input: Vec<u32> = label.chars().map(u32::from).collect();
    let mut out: String = label.chars().filter(char::is_ascii).collect();
    let basic = out.len() as u32;
    if basic > 0 {
        out.push('-');
    }
    let digit = |d: u32| -> char {
        // d < 36 by construction
        char::from(if d < 26 { b'a' + d as u8 } else { b'0' + (d - 26) as u8 })
    };
    let (mut n, mut delta, mut bias, mut handled) = (INITIAL_N, 0u32, INITIAL_BIAS, basic);
    while (handled as usize) < input.len() {
        let m = input.iter().copied().filter(|&c| c >= n).min()?;
        delta = delta.checked_add((m - n).checked_mul(handled + 1)?)?;
        n = m;
        for &c in &input {
            if c < n {
                delta = delta.checked_add(1)?;
            }
            if c == n {
                let mut q = delta;
                let mut k = BASE;
                loop {
                    let t = if k <= bias {
                        T_MIN
                    } else if k >= bias + T_MAX {
                        T_MAX
                    } else {
                        k - bias
                    };
                    if q < t {
                        break;
                    }
                    out.push(digit(t + (q - t) % (BASE - t)));
                    q = (q - t) / (BASE - t);
                    k += BASE;
                }
                out.push(digit(q));
                bias = adapt(delta, handled + 1, handled == basic);
                delta = 0;
                handled += 1;
            }
        }
        delta = delta.checked_add(1)?;
        n = n.checked_add(1)?;
    }
    Some(format!("xn--{out}"))
}

fn adapt(delta: u32, points: u32, first: bool) -> u32 {
    const BASE: u32 = 36;
    const T_MIN: u32 = 1;
    const T_MAX: u32 = 26;
    const SKEW: u32 = 38;
    const DAMP: u32 = 700;
    let mut delta = if first { delta / DAMP } else { delta / 2 };
    delta += delta / points;
    let mut k = 0;
    while delta > ((BASE - T_MIN) * T_MAX) / 2 {
        delta /= BASE - T_MIN;
        k += BASE;
    }
    k + (BASE - T_MIN + 1) * delta / (delta + SKEW)
}

/// A host as people read it: each `xn--` label decoded from punycode (RFC 3492), for the chrome to show beside the
/// ASCII form (plans/archive/Autofill-Tools.md §3.4, "Names"). A label that does not decode stays as it is.
pub fn unicode_host(host: &str) -> String {
    host.split('.')
        .map(|label| {
            label
                .strip_prefix("xn--")
                .and_then(depunycode)
                .unwrap_or_else(|| label.to_string())
        })
        .collect::<Vec<_>>()
        .join(".")
}

/// The decoding of [`punycode`]'s part after `xn--`.
fn depunycode(input: &str) -> Option<String> {
    const BASE: u32 = 36;
    const T_MIN: u32 = 1;
    const T_MAX: u32 = 26;
    let (basic, rest) = match input.rfind('-') {
        Some(at) => (&input[..at], &input[at + 1..]),
        None => ("", input),
    };
    if !basic.is_ascii() {
        return None;
    }
    let mut out: Vec<char> = basic.chars().collect();
    let (mut n, mut i, mut bias) = (128u32, 0u32, 72u32);
    let mut digits = rest.bytes().peekable();
    while digits.peek().is_some() {
        let old = i;
        let mut w = 1u32;
        let mut k = BASE;
        loop {
            let byte = digits.next()?;
            let digit = match byte {
                b'a'..=b'z' => u32::from(byte - b'a'),
                b'A'..=b'Z' => u32::from(byte - b'A'),
                b'0'..=b'9' => u32::from(byte - b'0') + 26,
                _ => return None,
            };
            i = i.checked_add(digit.checked_mul(w)?)?;
            let t = if k <= bias {
                T_MIN
            } else if k >= bias + T_MAX {
                T_MAX
            } else {
                k - bias
            };
            if digit < t {
                break;
            }
            w = w.checked_mul(BASE - t)?;
            k += BASE;
        }
        let length = out.len() as u32 + 1;
        bias = adapt(i - old, length, old == 0);
        n = n.checked_add(i / length)?;
        i %= length;
        out.insert(i as usize, char::from_u32(n)?);
        i += 1;
    }
    Some(out.into_iter().collect())
}
