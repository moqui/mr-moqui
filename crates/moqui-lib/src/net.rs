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

//! Which network addresses are internal, for the outbound guards (the HTTP client's in `http`, and the clients
//! that connect by themselves: SMTP, IPP), the deployer's list of the hosts they may go to, and the parts of a URL as those guards read it. Not behind the `http`
//! feature, so a crate without it has them.

/// The parts of a URL as the parser of every fetch in `http` reads it ([`url_parts`]).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct UrlParts {
    /// In lower case, without the colon.
    pub scheme: String,
    /// In lower case, with no brackets on an IPv6 address, and a number written as an address the address it is
    /// (`http://2852039166/`). None for a URL with no host (`mailto:`).
    pub host: Option<String>,
    /// The one written, else the scheme's default, if it has one.
    pub port: Option<u16>,
    /// Percent encoded, its `.` and `..` segments resolved.
    pub path: String,
    /// After the `?`, percent encoded.
    pub query: Option<String>,
    /// `user` or `user:password`, percent encoded.
    pub user_info: Option<String>,
}

/// The parts of `url`, or `None` for text that is not an absolute URL. `url::Url` is the parser the HTTP client uses
/// (reqwest re-exports it), so a check of these parts and the call that follows read one host. No lookup.
pub fn url_parts(url: &str) -> Option<UrlParts> {
    let parsed = url::Url::parse(url).ok()?;
    let user_info = match (parsed.username(), parsed.password()) {
        ("", None) => None,
        (user, None) => Some(user.to_string()),
        (user, Some(password)) => Some(format!("{user}:{password}")),
    };
    Some(UrlParts {
        scheme: parsed.scheme().to_string(),
        host: parsed
            .host_str()
            .filter(|host| !host.is_empty())
            .map(|host| host.trim_start_matches('[').trim_end_matches(']').to_string()),
        port: parsed.port_or_known_default(),
        path: parsed.path().to_string(),
        query: parsed.query().map(str::to_string),
        user_info,
    })
}

/// Reads `resource-facade@outbound-hosts` as it is now ([`install_outbound_hosts`]).
static OUTBOUND_HOSTS: std::sync::OnceLock<fn() -> String> = std::sync::OnceLock::new();

/// Have the full guard hold its requests to the list `read` answers, empty for no list: moqui-core's at its boot, which
/// has the conf. The first one given stays.
pub fn install_outbound_hosts(read: fn() -> String) {
    let _ = OUTBOUND_HOSTS.set(read);
}

/// Why a request that the full guard covers may not go to `host`: it is not on the deployer's list
/// (`resource-facade@outbound-hosts`, [`outbound_listed`]). None when it is, or when there is no list. `url` is an
/// HTTP request's. No lookup.
pub fn outbound_refusal(host: &str, port: u16, url: Option<&str>) -> Option<String> {
    let list = OUTBOUND_HOSTS.get()?();
    (!list.trim().is_empty() && !outbound_listed(&list, host, port, url))
        .then(|| format!("{host} is not one of the hosts a request may go to here (resource-facade@outbound-hosts)"))
}

/// Whether the deployer has set a list of hosts ([`outbound_refusal`]).
pub fn outbound_limited() -> bool {
    OUTBOUND_HOSTS.get().is_some_and(|read| !read().trim().is_empty())
}

/// Whether `list` has `host` and `port`. Its entries, apart by commas or white space, are a host (`api.example.com`, any
/// port), a host and port, `*.example.com` for every name below that one, or a URL (`https://api.example.com/v2`), which
/// an HTTP request's `url` must be at or under: its scheme, host and port, and its path or one below it. Each is read
/// by the parser that reads the URL, so upper case, an international name and a number written as an address compare
/// as what is called. An entry that does not parse lists nothing.
pub fn outbound_listed(list: &str, host: &str, port: u16, url: Option<&str>) -> bool {
    let plain = |host: &str| host.trim_end_matches('.').to_string();
    let host_of = |text: &str| {
        url_parts(&format!("http://{text}"))
            .and_then(|parts| parts.host)
            .map(|h| plain(&h))
    };
    let bracketed = if host.contains(':') && !host.starts_with('[') {
        format!("[{host}]")
    } else {
        host.to_string()
    };
    let Some(called) = host_of(&bracketed) else {
        return false;
    };
    list.split(|c: char| c == ',' || c.is_whitespace())
        .filter(|entry| !entry.is_empty())
        .any(|entry| {
            if entry.contains("://") {
                return url
                    .and_then(url_parts)
                    .zip(url_parts(entry))
                    .is_some_and(|(url, base)| {
                        let path = base.path.trim_end_matches('/');
                        (&url.scheme, &url.host, url.port) == (&base.scheme, &base.host, base.port)
                            && url.user_info.is_none()
                            && url
                                .path
                                .strip_prefix(path)
                                .is_some_and(|rest| rest.is_empty() || rest.starts_with('/'))
                    });
            }
            let (name, below) = entry.strip_prefix("*.").map_or((entry, false), |name| (name, true));
            // the last colon is a port's unless it is inside an IPv6 address
            let written = name
                .rsplit_once(':')
                .filter(|(host, _)| !host.contains(':') || host.ends_with(']'))
                .map(|(_, port)| port.parse::<u16>());
            let name = if written.is_none() && name.contains(':') && !name.starts_with('[') {
                host_of(&format!("[{name}]"))
            } else {
                host_of(name)
            };
            let Some(name) = name else { return false };
            written.is_none_or(|written| written == Ok(port))
                && if below {
                    called
                        .strip_suffix(name.as_str())
                        .is_some_and(|rest| rest.len() > 1 && rest.ends_with('.'))
                } else {
                    called == name
                }
        })
}

/// [`public_addresses`] of a host on the deployer's list ([`outbound_refusal`]): for a client that is not HTTP and is
/// told its host by a user or a stored row.
///
/// # Errors
///
/// Returns an error when the host is not on the list, does not resolve or has an internal address.
pub fn guarded_addresses(
    host: &str,
    port: u16,
) -> Result<Vec<std::net::SocketAddr>, Box<dyn std::error::Error + Send + Sync>> {
    match outbound_refusal(host, port, None) {
        Some(refusal) => Err(refusal.into()),
        None => public_addresses(host, port),
    }
}

/// [`non_link_local_addresses`] of a host on the deployer's list ([`outbound_refusal`]): [`guarded_addresses`] for a
/// row or a setting that allows the private network. What it allows is an internal address, not a host off the list.
///
/// # Errors
///
/// Returns an error when the host is not on the list, does not resolve or has only link-local addresses.
pub fn listed_addresses(
    host: &str,
    port: u16,
) -> Result<Vec<std::net::SocketAddr>, Box<dyn std::error::Error + Send + Sync>> {
    match outbound_refusal(host, port, None) {
        Some(refusal) => Err(refusal.into()),
        None => non_link_local_addresses(host, port),
    }
}

/// The addresses of `host`, or an error when any is internal: one internal address among public ones could still be
/// the one connected to. A caller that must not look the name up again (the lookup could answer differently) connects
/// to an address this returned.
///
/// # Errors
///
/// Returns an error when the name does not resolve or any of its addresses is internal.
pub fn public_addresses(
    host: &str,
    port: u16,
) -> Result<Vec<std::net::SocketAddr>, Box<dyn std::error::Error + Send + Sync>> {
    use std::net::ToSocketAddrs;

    let name = host.trim_start_matches('[').trim_end_matches(']');
    let addresses: Vec<std::net::SocketAddr> = (name, port).to_socket_addrs()?.collect();
    if addresses.iter().any(|address| internal_address(address.ip())) {
        return Err(format!("{host} is an internal address and is not allowed here").into());
    }
    Ok(addresses)
}

/// The addresses of `host` that are not link-local or a cloud metadata address ([`link_local_address`]), or an error
/// when none is left: the guard of a request that may go to the private network but never to the metadata service. A
/// caller connects only to an address this returned, as with [`public_addresses`], so the link-local ones are left out
/// rather than refusing the name: a `.local` name on macOS has `fe80::` addresses beside its IPv4 and ULA ones.
///
/// # Errors
///
/// Returns an error when the name does not resolve or all of its addresses are link-local.
pub fn non_link_local_addresses(
    host: &str,
    port: u16,
) -> Result<Vec<std::net::SocketAddr>, Box<dyn std::error::Error + Send + Sync>> {
    kept_addresses(
        host,
        resolve(host, port)?,
        link_local_address,
        "a link-local address and is never allowed",
    )
}

/// The addresses of `host` that are not a cloud metadata address ([`metadata_address`]), or an error when none is
/// left: the guard of a device on the LAN (a printer), which may have a self-assigned link-local address. A caller
/// connects only to an address this returned.
///
/// # Errors
///
/// Returns an error when the name does not resolve or all of its addresses are metadata addresses.
pub fn non_metadata_addresses(
    host: &str,
    port: u16,
) -> Result<Vec<std::net::SocketAddr>, Box<dyn std::error::Error + Send + Sync>> {
    kept_addresses(
        host,
        resolve(host, port)?,
        metadata_address,
        "a cloud metadata address and is never allowed",
    )
}

/// The addresses of `host` that are inside an organization's own network ([`inside_address`]), or an error when none is
/// left: the guard of a request whose words may not leave it, whatever its host's name answers by then. A caller connects
/// only to an address this returned.
///
/// # Errors
///
/// Returns an error when the name does not resolve or none of its addresses is inside.
pub fn inside_addresses(
    host: &str,
    port: u16,
) -> Result<Vec<std::net::SocketAddr>, Box<dyn std::error::Error + Send + Sync>> {
    let found = resolve(host, port)?;
    kept_addresses(host, found, |address| !inside_address(address), NOT_INSIDE)
}

/// What [`kept_addresses`] says of a host with no [`inside_address`].
pub(crate) const NOT_INSIDE: &str = "no address inside this network and is not allowed here";

fn resolve(host: &str, port: u16) -> std::io::Result<Vec<std::net::SocketAddr>> {
    use std::net::ToSocketAddrs;

    let name = host.trim_start_matches('[').trim_end_matches(']');
    Ok((name, port).to_socket_addrs()?.collect())
}

/// `found` without the addresses `refused` takes; an error naming `host` as `what` when none is left.
fn kept_addresses(
    host: &str,
    found: Vec<std::net::SocketAddr>,
    refused: fn(std::net::IpAddr) -> bool,
    what: &str,
) -> Result<Vec<std::net::SocketAddr>, Box<dyn std::error::Error + Send + Sync>> {
    if found.is_empty() {
        return Err(format!("{host} has no address").into());
    }
    let kept: Vec<std::net::SocketAddr> = found.into_iter().filter(|address| !refused(address.ip())).collect();
    if kept.is_empty() {
        return Err(format!("{host} is {what}").into());
    }
    Ok(kept)
}

/// Whether `address` is not a public unicast address: what `RestClient::deny_internal_addresses` and
/// [`public_addresses`] refuse. For IPv4: loopback, private, link-local, multicast, `0.0.0.0/8`, shared (CGNAT)
/// `100.64.0.0/10`, `192.0.0.0/24`, benchmarking `198.18.0.0/15`, documentation and `240.0.0.0/4` with broadcast. For
/// IPv6 only global unicast `2000::/3` is public, less the IETF protocol range `2001::/23` (Teredo among it) and the
/// documentation ranges; an address that carries an IPv4 address (IPv4-mapped, NAT64 `64:ff9b::/96`, 6to4 `2002::/16`)
/// is what that IPv4 address is.
pub fn internal_address(address: std::net::IpAddr) -> bool {
    match address {
        std::net::IpAddr::V4(v4) => {
            let [a, b, c, _] = v4.octets();
            v4.is_loopback()
                || v4.is_private()
                || v4.is_link_local()
                || v4.is_multicast()
                || v4.is_documentation()
                // "this network" 0.0.0.0/8, and shared address space (CGNAT) 100.64.0.0/10
                || a == 0
                || (a == 100 && (b & 0xc0) == 64)
                // IETF protocol assignments 192.0.0.0/24, benchmarking 198.18.0.0/15
                || (a == 192 && b == 0 && c == 0)
                || (a == 198 && (b & 0xfe) == 18)
                // reserved 240.0.0.0/4, the broadcast address among them
                || a >= 240
                // a cloud metadata address in a public range (Azure's WireServer)
                || METADATA_V4.contains(&v4.octets())
        }
        std::net::IpAddr::V6(v6) => {
            if let Some(v4) = embedded_ipv4(v6) {
                return internal_address(std::net::IpAddr::V4(v4));
            }
            let segments = v6.segments();
            // global unicast 2000::/3 only: loopback, unspecified, multicast, unique local fc00::/7, link-local
            // fe80::/10, site-local fec0::/10, IPv4-compatible ::/96, ::ffff:0:0:0/96 and 64:ff9b:1::/48 are outside
            (segments[0] & 0xe000) != 0x2000
                // IETF protocol assignments 2001::/23: Teredo 2001::/32, benchmarking, ORCHID
                || (segments[0] == 0x2001 && segments[1] < 0x0200)
                // documentation 2001:db8::/32 and 3fff::/20
                || (segments[0] == 0x2001 && segments[1] == 0x0db8)
                || (segments[0] & 0xfff0) == 0x3ff0
        }
    }
}

/// Whether `address` is one of an organization's own network: loopback, private (`10.0.0.0/8`, `172.16.0.0/12`,
/// `192.168.0.0/16`), shared `100.64.0.0/10` (a private overlay network's), or unique local `fc00::/7`, and no metadata
/// address. This is the short list of what may be allowed. [`internal_address`] is what to refuse and says yes when in
/// doubt: some of what it has besides leads to a public address (`64:ff9b:1::/48`, Teredo, and `198.18.0.0/15`, by which some
/// VPN clients stand for public names).
pub fn inside_address(address: std::net::IpAddr) -> bool {
    if let std::net::IpAddr::V6(v6) = address {
        if let Some(v4) = v6.to_ipv4_mapped() {
            return inside_address(std::net::IpAddr::V4(v4));
        }
    }
    let is_own = match address {
        std::net::IpAddr::V4(v4) => {
            let [a, b, ..] = v4.octets();
            v4.is_loopback() || v4.is_private() || (a == 100 && (b & 0xc0) == 64)
        }
        std::net::IpAddr::V6(v6) => v6.is_loopback() || (v6.segments()[0] & 0xfe00) == 0xfc00,
    };
    is_own && !link_local_address(address)
}

/// The cloud metadata and credential addresses besides `169.254.169.254`: Alibaba's `100.100.100.200`, Azure's
/// WireServer `168.63.129.16` (a public-range address answered only inside the virtual machine), Oracle Cloud's
/// `192.0.0.192`, AWS ECS's task credentials `169.254.170.2`, EKS Pod Identity's `169.254.170.23` and Tencent Cloud's
/// `169.254.0.23`. Those in `169.254.0.0/16` are listed for [`metadata_address`], which allows the rest of it.
const METADATA_V4: [[u8; 4]; 6] = [
    [100, 100, 100, 200],
    [168, 63, 129, 16],
    [192, 0, 0, 192],
    [169, 254, 170, 2],
    [169, 254, 170, 23],
    [169, 254, 0, 23],
];

/// The cloud metadata and credential addresses in IPv6 outside `fe80::/10`: AWS's `fd00:ec2::254`, EKS Pod Identity's
/// `fd00:ec2::23`, Google Compute Engine's `fd20:ce::254` (its IPv6-only instances' metadata server) and Oracle Cloud's
/// `fd00:c1::a9fe:a9fe` (on IPv6-only VNICs, Oracle's "Getting Instance Metadata").
const METADATA_V6: [[u16; 8]; 4] = [
    [0xfd00, 0x0ec2, 0, 0, 0, 0, 0, 0x0254],
    [0xfd00, 0x0ec2, 0, 0, 0, 0, 0, 0x0023],
    [0xfd20, 0x00ce, 0, 0, 0, 0, 0, 0x0254],
    [0xfd00, 0x00c1, 0, 0, 0, 0, 0xa9fe, 0xa9fe],
];

/// Whether `address` is link-local or a cloud metadata address: `169.254.0.0/16` (`169.254.169.254` among it),
/// `fe80::/10`, the [`METADATA_V4`] and [`METADATA_V6`] addresses, and those inside IPv6 as in
/// [`internal_address`]. Refused even for a request that may go to the private network.
pub fn link_local_address(address: std::net::IpAddr) -> bool {
    match address {
        std::net::IpAddr::V4(v4) => v4.is_link_local() || METADATA_V4.contains(&v4.octets()),
        std::net::IpAddr::V6(v6) => {
            if let Some(v4) = embedded_ipv4(v6) {
                return link_local_address(std::net::IpAddr::V4(v4));
            }
            (v6.segments()[0] & 0xffc0) == 0xfe80 || METADATA_V6.contains(&v6.segments())
        }
    }
}

/// Whether `address` is a cloud metadata address: `169.254.169.254`, the [`METADATA_V4`] and [`METADATA_V6`] addresses,
/// and those inside IPv6 as in [`internal_address`]. A subset of [`link_local_address`]: what even a device on the LAN
/// with a self-assigned address (a printer) never is.
pub fn metadata_address(address: std::net::IpAddr) -> bool {
    match address {
        std::net::IpAddr::V4(v4) => v4.octets() == [169, 254, 169, 254] || METADATA_V4.contains(&v4.octets()),
        std::net::IpAddr::V6(v6) => {
            if let Some(v4) = embedded_ipv4(v6) {
                return metadata_address(std::net::IpAddr::V4(v4));
            }
            METADATA_V6.contains(&v6.segments())
        }
    }
}

/// Whether `host` (a name or an address, bracketed or not) is this machine's loopback: `localhost`, `127.0.0.0/8`,
/// `::1`, or `::ffff:127.x.y.z`, the IPv4-mapped form of a loopback address. A plain-text connection to such a host
/// does not leave the machine. A name other than `localhost` is not looked up.
pub fn loopback_host(host: &str) -> bool {
    let name = host.trim().trim_start_matches('[').trim_end_matches(']');
    if name.eq_ignore_ascii_case("localhost") {
        return true;
    }
    match name.parse::<std::net::IpAddr>() {
        Ok(std::net::IpAddr::V4(v4)) => v4.is_loopback(),
        Ok(std::net::IpAddr::V6(v6)) => v6.is_loopback() || v6.to_ipv4_mapped().is_some_and(|v4| v4.is_loopback()),
        Err(_) => false,
    }
}

/// The IPv4 address an IPv6 address carries and is reached through: IPv4-mapped `::ffff:a.b.c.d`, NAT64
/// `64:ff9b::a.b.c.d` and 6to4 `2002:aabb:ccdd::/48`.
fn embedded_ipv4(v6: std::net::Ipv6Addr) -> Option<std::net::Ipv4Addr> {
    let segments = v6.segments();
    let [.., a, b, c, d] = v6.octets();
    if segments[..6] == [0, 0, 0, 0, 0, 0xffff] || segments[..6] == [0x64, 0xff9b, 0, 0, 0, 0] {
        return Some(std::net::Ipv4Addr::new(a, b, c, d));
    }
    if segments[0] == 0x2002 {
        let [a, b] = segments[1].to_be_bytes();
        let [c, d] = segments[2].to_be_bytes();
        return Some(std::net::Ipv4Addr::new(a, b, c, d));
    }
    None
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn public_addresses_refuses_an_internal_address_and_gives_a_public_one() {
        for host in ["127.0.0.1", "10.1.2.3", "169.254.169.254", "[::1]", "localhost"] {
            let err = public_addresses(host, 25).unwrap_err().to_string();
            assert!(err.contains("internal address"), "{host}: {err}");
        }
        let found = public_addresses("93.184.216.34", 587).unwrap();
        assert_eq!(found, vec!["93.184.216.34:587".parse().unwrap()]);
    }

    /// ASVS 1.3.6: what an entry of `resource-facade@outbound-hosts` lists, and what looks like it and is not.
    #[test]
    fn an_outbound_host_is_listed_by_its_name_port_or_url_and_by_nothing_like_it() {
        let listed = |list: &str, url: &str| {
            let parts = url_parts(url).unwrap();
            outbound_listed(list, &parts.host.unwrap(), parts.port.unwrap(), Some(url))
        };
        let list =
            "api.example.com, *.files.example.com hooks.example.net:8443,https://maps.example.org/v2/ , 93.184.216.34";
        for url in [
            "https://api.example.com/x",
            "http://API.example.com:8080/x",
            "https://api.example.com./x",
            "https://user:pw@api.example.com/x",
            "https://eu.files.example.com/",
            "https://a.b.files.example.com/",
            "https://hooks.example.net:8443/in",
            "https://maps.example.org/v2/tiles",
            "https://maps.example.org/v2",
            "http://1572395042/",
        ] {
            assert!(listed(list, url), "{url}");
        }
        for url in [
            "https://example.com/",
            "https://api.example.com.evil.example/",
            "https://api.example.com@evil.example/",
            "https://evil.example/api.example.com",
            "https://evilapi.example.com/",
            "https://files.example.com/",
            "https://evilfiles.example.com/",
            "https://hooks.example.net/in",
            "http://maps.example.org/v2/tiles",
            "https://maps.example.org/v20",
            "https://maps.example.org/v2/../admin",
            "https://user@maps.example.org/v2/tiles",
            "http://93.184.216.35/",
        ] {
            assert!(!listed(list, url), "{url}");
        }
        // an IPv6 address with and without a port, a name in letters other than Latin ones, and a client that is not HTTP
        assert!(listed("2606:4700::1111", "https://[2606:4700:0::1111]:444/"));
        assert!(listed("[2606:4700::1111]:444", "https://[2606:4700::1111]:444/"));
        assert!(!listed("[2606:4700::1111]:444", "https://[2606:4700::1111]/"));
        assert!(listed("b\u{fc}cher.example", "https://xn--bcher-kva.example/"));
        assert!(outbound_listed(list, "hooks.example.net", 8443, None));
        assert!(!outbound_listed(list, "maps.example.org", 443, None));
        // what does not parse lists nothing
        for bad in ["*", "*.", "http://", "hooks.example.net:no", ":443"] {
            assert!(!listed(bad, "https://hooks.example.net/"), "{bad}");
        }
    }

    #[test]
    fn internal_address_covers_every_range_that_is_not_public_unicast() {
        for ip in [
            "127.0.0.1",
            "10.1.2.3",
            "172.16.0.1",
            "192.168.1.1",
            "169.254.169.254",
            "100.64.0.1",
            "100.127.255.254",
            "0.1.2.3",
            "192.0.0.8",
            "192.0.2.1",
            "198.18.0.1",
            "198.19.255.1",
            "198.51.100.1",
            "203.0.113.1",
            "224.0.0.1",
            "255.255.255.255",
            "::1",
            "::",
            "fc00::1",
            "fd00:ec2::254",
            "fe80::1",
            "fec0::1",
            "ff02::1",
            "::ffff:10.0.0.1",
            "::ffff:0:a00:1",
            "::8.8.8.8",
            "64:ff9b::a00:1",
            "64:ff9b:1::1",
            "2002:0a00:0001::1",
            "2002:a9fe:a9fe::",
            "2001:0:4136:e378:8000:63bf:3fff:fdd2",
            "2001:2::1",
            "2001:10::1",
            "2001:db8::1",
            "3fff::1",
        ] {
            assert!(internal_address(ip.parse().unwrap()), "{ip}");
        }
        for ip in [
            "8.8.8.8",
            "93.184.216.34",
            "100.128.0.1",
            "198.20.0.1",
            "2606:4700::1111",
            "2a00:1450::1",
            "::ffff:8.8.8.8",
            "64:ff9b::808:808",
            "2002:0808:0808::1",
        ] {
            assert!(!internal_address(ip.parse().unwrap()), "{ip}");
        }
    }

    #[test]
    fn loopback_hosts_are_this_machine_only() {
        for host in [
            "localhost",
            "LocalHost",
            "127.0.0.1",
            "127.8.9.10",
            "::1",
            "[::1]",
            "::ffff:127.0.0.1",
            "[::ffff:7f00:1]",
        ] {
            assert!(loopback_host(host), "{host}");
        }
        for host in [
            "192.0.2.10",
            "10.0.0.1",
            "docker.example.com",
            "localhost.example.com",
            "::",
            "::ffff:10.0.0.1",
            "64:ff9b::7f00:1",
            "",
        ] {
            assert!(!loopback_host(host), "{host}");
        }
    }

    #[test]
    fn link_local_and_metadata_addresses_are_refused_and_private_ones_are_not() {
        for ip in [
            "169.254.169.254",
            "169.254.0.1",
            "100.100.100.200",
            "168.63.129.16",
            "192.0.0.192",
            "::ffff:168.63.129.16",
            "fe80::1",
            "fd00:ec2::254",
            "fd20:ce::254",
            "::ffff:169.254.169.254",
            "2002:a9fe:a9fe::1",
        ] {
            assert!(link_local_address(ip.parse().unwrap()), "{ip}");
        }
        for ip in ["127.0.0.1", "10.0.0.5", "192.168.1.1", "fd00::1", "8.8.8.8"] {
            assert!(!link_local_address(ip.parse().unwrap()), "{ip}");
        }
        assert!(non_link_local_addresses("169.254.169.254", 80).is_err());
        assert!(non_link_local_addresses("127.0.0.1", 80).is_ok());
        // Azure's WireServer is in a public range, and the full guard refuses it too
        assert!(internal_address("168.63.129.16".parse().unwrap()));
        assert!(!internal_address("168.63.129.17".parse().unwrap()));
    }

    #[test]
    fn inside_is_a_short_list_and_not_all_that_is_internal() {
        let inside = [
            "127.0.0.1",
            "10.1.2.3",
            "172.17.0.2",
            "192.168.65.254",
            "100.64.0.7",
            "::1",
            "fd12:3456::1",
            "::ffff:10.0.0.5",
        ];
        for ip in inside {
            let address = ip.parse().unwrap();
            assert!(inside_address(address) && internal_address(address), "{ip}");
        }
        for ip in [
            "93.184.216.34",
            "2606:4700::1",
            "::ffff:93.184.216.34",
            // internal, and yet no address of one's own
            "64:ff9b:1::1",
            "2001::1",
            "64:ff9b::a00:1",
            "2002:a00:1::1",
            "198.18.0.1",
            "0.0.0.0",
            "::",
            "169.254.10.5",
            "fe80::1",
            "100.100.100.200",
            "fd00:ec2::254",
        ] {
            assert!(!inside_address(ip.parse().unwrap()), "{ip}");
        }
        assert!(inside_addresses("localhost", 80).is_ok());
        let refused = inside_addresses("93.184.216.34", 80).unwrap_err().to_string();
        assert!(refused.contains("is no address inside this network"), "{refused}");
    }

    /// A name's link-local addresses are left out and the rest connected to (a `.local` name on macOS has `fe80::` ones
    /// beside its IPv4 and ULA addresses); a name with only link-local or metadata addresses is refused.
    #[test]
    fn link_local_addresses_are_left_out_of_a_name_and_the_rest_kept() {
        let addresses = |list: &[&str]| -> Vec<std::net::SocketAddr> {
            list.iter()
                .map(|ip| std::net::SocketAddr::new(ip.parse().unwrap(), 631))
                .collect()
        };
        let what = "a link-local address and is never allowed";
        let mixed = addresses(&["fe80::1", "10.0.0.5", "fe80::4c0:b2d0:7b7e:c1d4", "fd20:7246:a231::1"]);
        assert_eq!(
            kept_addresses("cups.local", mixed, link_local_address, what).unwrap(),
            addresses(&["10.0.0.5", "fd20:7246:a231::1"])
        );
        let only = addresses(&["fe80::1", "169.254.169.254"]);
        let refused = kept_addresses("cups.local", only, link_local_address, what).unwrap_err();
        assert_eq!(
            refused.to_string(),
            "cups.local is a link-local address and is never allowed"
        );
        // a printer's self-assigned address is kept; a metadata address is not
        let lan = addresses(&["169.254.10.5", "fe80::1", "169.254.169.254", "fd00:ec2::254"]);
        assert_eq!(
            kept_addresses("printer.local", lan, metadata_address, "metadata").unwrap(),
            addresses(&["169.254.10.5", "fe80::1"])
        );
        assert!(non_link_local_addresses("169.254.169.254", 80).is_err());
        assert!(non_metadata_addresses("169.254.10.5", 80).is_ok());
        assert!(non_metadata_addresses("[::ffff:169.254.169.254]", 80).is_err());
        assert!(!metadata_address("169.254.10.5".parse().unwrap()));
        // the metadata and credential addresses of ECS, EKS Pod Identity, Tencent and Oracle's IPv6-only VNICs
        for ip in [
            "169.254.170.2",
            "169.254.170.23",
            "fd00:ec2::23",
            "169.254.0.23",
            "fd00:c1::a9fe:a9fe",
        ] {
            let ip: std::net::IpAddr = ip.parse().unwrap();
            assert!(
                metadata_address(ip) && link_local_address(ip) && internal_address(ip),
                "{ip}"
            );
        }
    }
}
