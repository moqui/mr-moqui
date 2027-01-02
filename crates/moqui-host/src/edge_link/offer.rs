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

//! Attaching a local node (plans/archive/Edge-Node.md §5.7, E10), the edge node's side: what it offers ([`offer`], the link's
//! GetOffer, and the area names of its Hello), and the local node's Configure ([`configure`]): its host names applied
//! with E2's host code, only this node's and never a name another node holds, and the rest of its setup kept on its
//! `moqui.edge.EdgeClient` row. Everything a local node sends is checked as input from any client (§5.8,
//! `moqui_core::edge::setup::check_setup`). The conversions between the messages and `moqui_core::edge::setup` are
//! here too, for the local node's dialer.

use std::net::IpAddr;

use moqui_core::context::ExecutionContextFactory;
use moqui_core::edge::media::SipTrunkState;
use moqui_core::edge::setup::{
    self, CallsOffer, ChatOffer, Configured, EdgeOffer, EdgeSetup, HostResult, MailOffer, PassOffer, SipOffer,
    SshOffer, XmppOffer,
};
use moqui_core::edge::{EdgeHostInfo, HOST_PASSTHROUGH, HOST_TERMINATE};
use moqui_lib::error::Error;

use super::proto::{
    CallsOffer as ProtoCalls, ChatOffer as ProtoChat, ConfigureReply, ConfigureRequest, HostSetting,
    MailOffer as ProtoMail, Offer, PassOffer as ProtoPass, SipOffer as ProtoSip, SipTrunk, SshOffer as ProtoSsh,
    WebOffer, XmppOffer as ProtoXmpp, XmppSetup,
};
use super::{hosts, store, EdgeConfig};

fn property(name: &str) -> String {
    moqui_core::context::conf_env::setting_or_property(name)
        .trim()
        .to_string()
}

fn on(name: &str) -> bool {
    matches!(property(name).to_ascii_lowercase().as_str(), "true" | "y" | "yes" | "1")
}

/// The edge node's DKIM key record and selector, which sign its local nodes' mail with the MTA in moqui; none in a
/// build without the mail client, or with no key.
#[cfg(feature = "imap")]
fn dkim() -> (String, String) {
    match moqui_mail::auth::dkim_record() {
        Ok(record) => (moqui_mail::auth::selector(), record),
        Err(err) => {
            tracing::warn!("Edge offer: no DKIM record: {err}");
            (moqui_mail::auth::selector(), String::new())
        }
    }
}

#[cfg(not(feature = "imap"))]
fn dkim() -> (String, String) {
    (String::new(), String::new())
}

/// Whether this node's SMTP listener runs now, as the listener registry last left it (plans/archive/Runtime-Config.md RC8):
/// turned on or off while the server runs, the next offer, the next link's Hello and, on a link already up, the next
/// Ping's answer (RC11-b) say so.
#[cfg(feature = "inbound-smtp")]
pub(crate) fn smtp_running(factory: &ExecutionContextFactory) -> bool {
    crate::smtp::running(factory)
}

#[cfg(not(feature = "inbound-smtp"))]
pub(crate) fn smtp_running(_factory: &ExecutionContextFactory) -> bool {
    false
}

/// The area name of the edge node's mail in its Hello.
pub(crate) const MAIL_AREA: &str = "mail";
/// The area name of the edge node's XMPP tunnel ports in its Hello.
pub(crate) const XMPP_AREA: &str = "xmpp";

/// Whether one of this node's conf XMPP tunnel ports runs now, as the listener registry last left them
/// (plans/archive/Runtime-Config.md RC8).
pub(crate) fn xmpp_tunnels_running(factory: &ExecutionContextFactory) -> bool {
    super::tunnel::conf_port(factory, super::TUNNEL_XMPP).is_some()
        || super::tunnel::conf_port(factory, super::TUNNEL_XMPPS).is_some()
}

/// Put `area` into `areas` when `on`, after the last of `after` there (first when none is), as [`areas`] orders them.
pub(crate) fn put_area(areas: &mut Vec<String>, area: &str, on: bool, after: &[&str]) {
    if !on || areas.iter().any(|named| named == area) {
        return;
    }
    let at = areas
        .iter()
        .rposition(|named| after.contains(&named.as_str()))
        .map_or(0, |last| last + 1);
    areas.insert(at, area.to_string());
}

/// What this edge node offers, without a node's host names (those are [`offer`]'s). Its mail and its conf tunnel ports
/// are as they run now, not as the conf said at the start (plans/archive/Runtime-Config.md RC8).
fn base_offer(factory: &ExecutionContextFactory, config: &EdgeConfig) -> Offer {
    let listener = smtp_running(factory);
    let mta = if property("mail-delivery@mta") == "moqui" {
        "moqui"
    } else {
        "postfix"
    };
    let (dkim_selector, dkim_record) = if listener && mta == "moqui" {
        dkim()
    } else {
        (String::new(), String::new())
    };
    let mx_host = mx_host(
        &property("edge@mx-host"),
        &property("smtp-server@hostname"),
        &config.public_names,
    );
    let webhooks = cfg!(feature = "channels") && on("channels@webhooks-enabled");
    let public_url = match property(setup::CHAT_PUBLIC_URL) {
        url if !url.is_empty() => url.trim_end_matches('/').to_string(),
        _ => config
            .public_names
            .first()
            .map(|name| format!("https://{name}"))
            .unwrap_or_default(),
    };
    let addresses: Vec<String> = ip_list(&property("edge@public-addresses"), |text| {
        tracing::error!("edge@public-addresses: {text} is not an IP address; it is left out");
    });
    // the tunnel ports that run (edge@xmpp-port, edge@xmpp-tls-port), never the server's own XMPP ports: on an
    // all-in-one node a tunnel port that is one of them is not listened on (listeners/edge.rs), so it is not offered (§10)
    let xmpp_tunnel = super::tunnel::conf_port(factory, super::TUNNEL_XMPP);
    let xmpp_tls_tunnel = super::tunnel::conf_port(factory, super::TUNNEL_XMPPS);
    let ssh_tunnel = super::tunnel::conf_port(factory, super::TUNNEL_SSH);
    let mut offer = Offer {
        web: Some(WebOffer {
            public_names: config.public_names.clone(),
            modes: vec![HOST_PASSTHROUGH.to_string(), HOST_TERMINATE.to_string()],
        }),
        mail: Some(ProtoMail {
            available: listener,
            mta: mta.to_string(),
            listener,
            mx_host,
            bounce_domain: property("mail-delivery@bounce-domain"),
            dkim_selector,
            dkim_record,
            // this node's own; [`offer`] adds its cluster's other live members'
            sender_addresses: own_senders(),
        }),
        chat: Some(ProtoChat { webhooks, public_url }),
        pass: Some(ProtoPass {
            available: factory.components().iter().any(|component| component.name == "mr-pass"),
            client_id: moqui_core::pass_authority::DEFAULT_EDGE_CLIENT.to_string(),
        }),
        xmpp: Some(ProtoXmpp {
            available: xmpp_tunnel.is_some() || xmpp_tls_tunnel.is_some(),
            port: xmpp_tunnel.map_or(0, |address| u32::from(address.port())),
            tls_port: xmpp_tls_tunnel.map_or(0, |address| u32::from(address.port())),
            other_node: false,
            needs_node: false,
            s2s_port: s2s_port(factory).map_or(0, u32::from),
        }),
        // the media node as it advertises itself while it runs (E7), the address and TURN's URLs its Hello carries
        calls: Some(
            match moqui_core::edge::media::advert(factory).filter(|advert| !advert.media_address.is_empty()) {
                Some(advert) => ProtoCalls {
                    available: true,
                    media_address: advert.media_address,
                    turn_urls: advert.turn_urls,
                    other_nodes: false,
                },
                None => ProtoCalls::default(),
            },
        ),
        // the SIP engine as it advertises itself (E8), and the trunks it loaded (E10 phones)
        sip: Some(match moqui_core::edge::media::sip_advert(factory) {
            Some(advert) => ProtoSip {
                available: true,
                sip_address: advert.sip_address,
                tls_address: advert.tls_address,
                domain: advert.domain,
                registrar: advert.registrar,
                trunks: moqui_core::edge::media::sip_trunks(factory)
                    .into_iter()
                    .map(|trunk| SipTrunk {
                        voice_trunk_id: trunk.voice_trunk_id,
                        name: trunk.name,
                        state: trunk.state,
                        error: trunk.error,
                    })
                    .collect(),
                fallbacks: 0,
                other_nodes: false,
            },
            None => ProtoSip::default(),
        }),
        // the conf's SSH tunnel port while it runs; a node's own EdgePort row, and whether the conf's goes to it, are
        // [`ssh_node`]'s
        ssh: Some(ProtoSsh {
            available: ssh_tunnel.is_some(),
            host: config.public_names.first().cloned().unwrap_or_default(),
            port: ssh_tunnel.map_or(0, |address| u32::from(address.port())),
        }),
        not_available: setup::NOT_AVAILABLE.iter().map(|area| (*area).to_string()).collect(),
        addresses,
        node_hosts: Vec::new(),
    };
    for_role(&mut offer, moqui_core::edge::settings(factory).role);
    offer
}

/// The host name a local node's MX records name: `edge@mx-host` (`conf_mx`; behind a front node the front's name, where
/// mail comes in at its `smtp` EdgePort), else `smtp-server@hostname`, else this node's first public name.
pub(crate) fn mx_host(conf_mx: &str, smtp_hostname: &str, public_names: &[String]) -> String {
    [conf_mx.trim(), smtp_hostname.trim()]
        .into_iter()
        .find(|name| !name.is_empty())
        .map(str::to_string)
        .or_else(|| public_names.first().cloned())
        .unwrap_or_default()
}

/// The IP addresses of a comma or space separated list (`edge@public-addresses`, `edge@mail-addresses`), each as
/// `IpAddr` writes it; `bad` is told of each item that is not one, which is left out.
pub(crate) fn ip_list(text: &str, mut bad: impl FnMut(&str)) -> Vec<String> {
    text.split([',', ' '])
        .map(str::trim)
        .filter(|text| !text.is_empty())
        .filter_map(|text| match text.parse::<IpAddr>() {
            Ok(ip) => Some(ip.to_string()),
            Err(_) => {
                bad(text);
                None
            }
        })
        .collect()
}

/// The addresses this node's mail leaves from: `edge@mail-addresses`, else `edge@public-addresses`.
fn own_senders() -> Vec<String> {
    ip_list(&moqui_core::cluster::mail_addresses(), |text| {
        tracing::error!(
            "The mail's sender addresses (edge@mail-addresses, else edge@public-addresses): {text} is not an IP \
             address; it is left out"
        );
    })
}

/// The addresses a local node's mail leaves from (plans/archive/Edge-Node2.md E19), for its SPF record: this node's own
/// (`own`, [`own_senders`]) and each live member's of its cluster (`rows`, their `mailAddresses`), each once, in that
/// order. A row whose list has an item that is not an address is left that item: its own member logs it.
pub(crate) fn sender_addresses(own: &[String], rows: &[moqui_core::cluster::MemberReport]) -> Vec<String> {
    let mut senders: Vec<String> = Vec::new();
    let members = rows
        .iter()
        .filter(|row| row.live)
        .flat_map(|row| ip_list(&row.mail_addresses, |_| {}));
    for address in own.iter().cloned().chain(members) {
        if !senders.contains(&address) {
            senders.push(address);
        }
    }
    senders
}

/// The members of this node's cluster from their rows, for [`sender_addresses`]; none on a node with no cluster, and
/// none (logged) when the rows cannot be read, so the offer names this node's own addresses alone.
fn cluster_rows(factory: &ExecutionContextFactory) -> Vec<moqui_core::cluster::MemberReport> {
    if moqui_core::cluster::instance_id(factory).is_none() {
        return Vec::new();
    }
    let Some(facade) = factory.entity() else {
        return Vec::new();
    };
    moqui_core::cluster::member_report(factory, &facade).unwrap_or_else(|err| {
        tracing::error!("Edge offer: the cluster's members were not read for the mail's sender addresses: {err}");
        Vec::new()
    })
}

/// What a node of `role` offers of its option sets (plans/archive/Edge-Node2.md §4.3): a front node (`front`) web access and
/// ports only, an edge node behind a front (`edge`) no web access or ports of its own, which the front forwards; the
/// rest both. Each area it does not have is named not available.
pub(crate) fn for_role(offer: &mut Offer, role: moqui_core::edge::NodeRole) {
    let mut without = Vec::new();
    if !role.has_front() {
        offer.web = Some(WebOffer::default());
        offer.xmpp = Some(ProtoXmpp::default());
        offer.ssh = Some(ProtoSsh::default());
        without.extend(["web", "xmpp"]);
    }
    if !role.has_edge() {
        offer.mail = Some(ProtoMail::default());
        offer.chat = Some(ProtoChat::default());
        offer.pass = Some(ProtoPass::default());
        offer.calls = Some(ProtoCalls::default());
        offer.sip = Some(ProtoSip::default());
        without.extend(["mail", "chat", "pass", CALLS_AREA, SIP_AREA]);
    }
    for area in without {
        if !offer.not_available.iter().any(|named| named == area) {
            offer.not_available.push(area.to_string());
        }
    }
}

/// The areas this edge node offers, by name, for its Hello: web always, and mail, chat, pass, xmpp, calls and sip when
/// they are set up. Mail, xmpp, calls and sip are named as of now; the Hello names them as the SMTP listener, the conf
/// tunnel ports, the media socket or the SIP engine is at each link (`accept.rs` `hello`).
pub(crate) fn areas(factory: &ExecutionContextFactory, config: &EdgeConfig) -> Vec<String> {
    let offer = base_offer(factory, config);
    let mut areas = Vec::new();
    if offer.web.as_ref().is_some_and(|web| !web.modes.is_empty()) {
        areas.push("web".to_string());
    }
    if offer.mail.as_ref().is_some_and(|mail| mail.available) {
        areas.push(MAIL_AREA.to_string());
    }
    if offer.chat.as_ref().is_some_and(|chat| chat.webhooks) {
        areas.push("chat".to_string());
    }
    if offer.pass.as_ref().is_some_and(|pass| pass.available) {
        areas.push("pass".to_string());
    }
    if offer.xmpp.as_ref().is_some_and(|xmpp| xmpp.available) {
        areas.push(XMPP_AREA.to_string());
    }
    if offer.calls.as_ref().is_some_and(|calls| calls.available) {
        areas.push(CALLS_AREA.to_string());
    }
    if offer.sip.as_ref().is_some_and(|sip| sip.available) {
        areas.push(SIP_AREA.to_string());
    }
    areas
}

/// The area name of the edge node as media node (E7) in its Hello.
pub(crate) const CALLS_AREA: &str = "calls";
/// The area name of the edge node's SIP engine (E8, E10 phones) in its Hello.
pub(crate) const SIP_AREA: &str = "sip";

/// For the SIP offer to local node `node`: its numbers with a fallback in its copy of `voiceFallbacks`. The engine
/// reads every pairing's copies (E16), so other pairings take nothing from this one.
fn sip_copies(factory: &ExecutionContextFactory, node: &str) -> Result<u32, Error> {
    let Some(facade) = factory.entity() else {
        return Ok(0);
    };
    let fallbacks = facade
        .find(moqui_core::edge::replica::VALUE)?
        .eq("pairedNodeId", moqui_lib::object::Value::string(node))
        .eq(
            "setName",
            moqui_lib::object::Value::string(moqui_core::edge::sip::FALLBACKS_SET),
        )
        .disable_authz()
        .count()?;
    Ok(u32::try_from(fallbacks).unwrap_or(0))
}

fn host_setting(host: &EdgeHostInfo) -> HostSetting {
    HostSetting {
        host_name: host.host_name.clone(),
        mode: host.mode_enum_id.clone(),
        error: String::new(),
    }
}

/// The XMPP part of the offer to local node `node` (plans/archive/Edge-Node2.md §4.1, E16): the ports of its own `EdgePort`
/// rows when it has any (a pair of ports per node), else the ports of every domain (`edge@xmpp-port`,
/// `edge@xmpp-tls-port`; on an all-in-one node without them, its own XMPP ports), which take its clients by the XMPP
/// domain of its last Configure. `needs_node` when those cannot find it: it named no domain and is not the one active
/// pairing (`tunnel::xmpp_route`). `other_node` is no longer set: no port goes to another node by a setting. A read
/// that fails is logged, and the offer is the ports of every domain.
pub(crate) fn xmpp_node(factory: &ExecutionContextFactory, node: &str, xmpp: &mut ProtoXmpp) {
    xmpp.other_node = false;
    if moqui_core::edge::settings(factory).all_in_one() {
        let (own, own_tls) = crate::xmpp::client_ports(factory);
        if xmpp.port == 0 {
            xmpp.port = own.map_or(0, u32::from);
        }
        if xmpp.tls_port == 0 {
            xmpp.tls_port = own_tls.map_or(0, u32::from);
        }
    }
    let read = store::facade(factory).and_then(|facade| {
        let rows = moqui_core::edge::ports::list(&facade, Some(node))?;
        let domain = super::tunnel::xmpp_domains(&facade)?
            .into_iter()
            .find(|(paired, _)| paired == node)
            .map(|(_, domain)| domain)
            .unwrap_or_default();
        Ok((rows, domain, moqui_core::edge::claims::active_nodes(&facade)?))
    });
    let (rows, domain, active) = read.unwrap_or_else(|err| {
        tracing::error!("Edge offer to {node}: its XMPP ports and domain were not read: {err}");
        (Vec::new(), String::new(), Vec::new())
    });
    let row_port = |kind: &str| {
        rows.iter()
            .find(|row| row.tunnel_kind == kind)
            .map(|row| u32::from(row.port))
    };
    let (starttls, direct) = (row_port(super::TUNNEL_XMPP), row_port(super::TUNNEL_XMPPS));
    if starttls.is_some() || direct.is_some() {
        xmpp.port = starttls.unwrap_or(0);
        xmpp.tls_port = direct.unwrap_or(0);
        xmpp.needs_node = false;
    } else {
        xmpp.needs_node = domain.is_empty() && !matches!(active.as_slice(), [only] if only == node);
    }
    xmpp.available = xmpp.port > 0 || xmpp.tls_port > 0;
    xmpp.s2s_port = s2s_port(factory).map_or(0, u32::from);
}

/// The XMPP federation port the paired nodes' domains are served on (J4): an all-in-one node's own s2s port, else the
/// edge node's `edge@xmpp-s2s-port` while it runs.
fn s2s_port(factory: &ExecutionContextFactory) -> Option<u16> {
    if moqui_core::edge::settings(factory).all_in_one() {
        #[cfg(feature = "xmpp")]
        return crate::xmpp::s2s_address(factory).map(|address| address.port());
        #[cfg(not(feature = "xmpp"))]
        return None;
    }
    #[cfg(feature = "xmpp")]
    {
        factory
            .extension_if_present::<crate::listeners::Addresses>()?
            .get(crate::listeners::xmpp_s2s_name())
            .map(|address| address.port())
    }
    #[cfg(not(feature = "xmpp"))]
    None
}

/// The SSH part of the offer to local node `node` (E16): the port of its own `EdgePort` row of kind ssh when it has
/// one, else the conf's `edge@ssh-tunnel-port` while it is the one active pairing (the port goes to no other), else
/// none. A node with no front set offers none (`for_role`). A read that fails is logged and offers no port: the conf's
/// port may be another pairing's, and the next offer (at the next link) reads again.
pub(crate) fn ssh_node(factory: &ExecutionContextFactory, node: &str, ssh: &mut ProtoSsh) {
    let read = store::facade(factory).and_then(|facade| {
        let rows = moqui_core::edge::ports::list(&facade, Some(node))?;
        Ok((rows, moqui_core::edge::claims::active_nodes(&facade)?))
    });
    let (rows, only) = match read {
        Ok((rows, active)) => {
            let only = matches!(active.as_slice(), [only] if only == node);
            (rows, only)
        }
        Err(err) => {
            tracing::error!("Edge offer to {node}: its SSH port was not read, so none is offered: {err}");
            (Vec::new(), false)
        }
    };
    let own = rows
        .iter()
        .find(|row| row.tunnel_kind == super::TUNNEL_SSH)
        .map(|row| u32::from(row.port));
    ssh.port = match own {
        Some(port) => port,
        None if only => ssh.port,
        None => 0,
    };
    ssh.available = ssh.port > 0;
}

/// What this edge node offers local node `node` now, with its host names here. Nothing in it depends on the other
/// nodes linked now (`_linked`): each area is by pairing (E16).
pub(crate) fn offer(
    factory: &ExecutionContextFactory,
    config: &EdgeConfig,
    node: &str,
    _linked: &[String],
) -> Result<Offer, Error> {
    let mut offer = base_offer(factory, config);
    offer.node_hosts = hosts::list(factory, Some(node))?.iter().map(host_setting).collect();
    // the mail leaves from any live member of an edge cluster: the SPF record names each one's addresses (E19)
    if let Some(mail) = offer.mail.as_mut().filter(|mail| mail.available) {
        mail.sender_addresses = sender_addresses(&mail.sender_addresses, &cluster_rows(factory));
    }
    if let Some(xmpp) = offer.xmpp.as_mut() {
        xmpp_node(factory, node, xmpp);
    }
    if let Some(ssh) = offer
        .ssh
        .as_mut()
        .filter(|_| moqui_core::edge::settings(factory).role.has_front())
    {
        ssh_node(factory, node, ssh);
    }
    // the media driver keys rooms by node and call (E12) and each pairing has its own TURN secret (E16), so other
    // pairings take nothing from this one's calls: `other_nodes` stays false
    if let Some(sip) = offer.sip.as_mut().filter(|sip| sip.available) {
        // E16: this pairing's trunks and the realm of its phones, not another pairing's
        sip.trunks = moqui_core::edge::media::sip_trunks_of(factory, node)
            .into_iter()
            .map(|trunk| SipTrunk {
                voice_trunk_id: trunk.voice_trunk_id,
                name: trunk.name,
                state: trunk.state,
                error: trunk.error,
            })
            .collect();
        if let Some((domain, registrar)) = moqui_core::edge::sip::pairing_realm(factory, node, false) {
            sip.domain = domain;
            sip.registrar = registrar;
        }
        // a count that does not read leaves the rest of the offer: no fallbacks said
        sip.fallbacks = sip_copies(factory, node).unwrap_or_else(|err| {
            tracing::error!("Edge offer to {node}: the SIP copies were not counted: {err}");
            0
        });
    }
    Ok(offer)
}

/// The text a Configure answers for a name another node holds: which node is not the asker's business
/// (plans/archive/Edge-Node2.md §4.1).
const HELD: &str = moqui_core::edge::claims::HELD_BY_ANOTHER;
/// The text for a name of the edge node's own.
const OWN: &str = "the edge node answers for this name itself";
/// The text for a name asked for while the edge node's own could not be read.
const UNCHECKED: &str = "the edge node could not check this name now: ask for it again";

/// The names no local node's setup may claim, nor their subdomains: the edge node's public names and the server's
/// own host names (`moqui_core::edge::claims::own_host_names`: its web host, SMTP (MX) host, bounce domain, the host
/// of its chat address and its mr-pass sites' hosts; on an all-in-one node its XMPP and SIP domains too), and the host of
/// its own `edge@link-url`, where nodes dial it for their links. A name the
/// operator gives a node on Edge Clients is not checked against them.
///
/// # Errors
///
/// The server's own names cannot all be read: no name is taken then.
pub(crate) fn reserved_names(factory: &ExecutionContextFactory, config: &EdgeConfig) -> Result<Vec<String>, Error> {
    let mut names: Vec<String> = config.public_names.clone();
    names.extend(moqui_core::edge::claims::own_host_names(factory)?);
    // the name this node is dialed at for its links (its edge@link-url): no pairing's host may take them (§4.7)
    names.extend(moqui_core::edge::claims::url_host(&config.link_url));
    names.retain(|name| !name.trim().is_empty());
    Ok(names)
}

/// The item names of a Configure's setup fields, for a refusal.
fn item_label(field: &str) -> &'static str {
    match field {
        "mailDomains" => "mail domain",
        "chatBridgeIds" => "chat bridge",
        "xmppDomain" => "XMPP domain",
        "sipDomain" => "SIP domain",
        "passSites" => "PASS site",
        _ => "item",
    }
}

/// Take out of local node `node`'s kept setup each item another holder has (`moqui_core::edge::claims::
/// check_setup_claims`): on an all-in-one node the server (a chat bridge, its XMPP or SIP domain, a mail domain held
/// whole), and another pairing (its XMPP or SIP domain, a PASS site: the first claim holds). Each is answered as a
/// result with the setup field as its mode and an error: the server's own item named as such, another pairing's with
/// only [`HELD`]. The holder is logged, not sent. A mail domain the server also has addresses in is kept and logged.
fn refuse_claimed_items(
    factory: &ExecutionContextFactory,
    node: &str,
    setup: &mut serde_json::Value,
) -> Result<Vec<HostSetting>, Error> {
    let facade = store::facade(factory)?;
    let found = moqui_core::edge::claims::check_setup_claims(factory, &facade, node, setup);
    for (domain, count) in &found.shared_domains {
        tracing::info!(
            "Edge node: local node {node} takes mail for {domain}, where the server also has {count} addresses of its \
             own; the domain is split between them by address"
        );
    }
    Ok(found
        .refused
        .into_iter()
        .map(|refused| {
            let label = item_label(refused.field);
            tracing::warn!(
                "Edge node: local node {node} asked for {label} {}, which {} holds; refused",
                refused.key,
                refused.holder
            );
            HostSetting {
                error: if refused.by_pairing {
                    HELD.to_string()
                } else {
                    format!("{label} {} is the server's own", refused.key)
                },
                host_name: refused.key,
                mode: refused.field.to_string(),
            }
        })
        .collect())
}

/// What a Configure of local node `node` asks of a set this node's `role` has not (plans/archive/Edge-Node2.md §4.3): host names
/// and the XMPP domain on a node without the front set (an edge node behind a front node, whose web access the front
/// forwards), mail domains, chat bridges, PASS sites and the SIP domain on a node without the edge set (a front node).
/// Each is answered refused and taken out of `checked`.
fn refuse_other_sets(
    role: moqui_core::edge::NodeRole,
    node: &str,
    checked: &mut EdgeSetup,
    sip_domain: &mut String,
) -> Vec<HostSetting> {
    let mut refused = Vec::new();
    let mut refuse = |name: &str, field: &str, why: &str| {
        refused.push(HostSetting {
            host_name: name.to_string(),
            mode: field.to_string(),
            error: why.to_string(),
        });
    };
    if !role.has_front() {
        let why =
            "this edge node forwards no web access or ports (instance@node-role edge): the front node takes this name";
        if checked.set_hosts {
            for host in &checked.hosts {
                refuse(&host.host_name, &host.mode_enum_id, why);
            }
            checked.hosts.clear();
            checked.set_hosts = false;
        }
        if !checked.xmpp_domain.is_empty() {
            refuse(&checked.xmpp_domain, "xmppDomain", why);
            checked.xmpp_domain.clear();
        }
    }
    if !role.has_edge() {
        let why = "this front node has no mail, chat, PASS or SIP (instance@node-role front): its edge node takes this";
        for (field, items) in [
            ("mailDomains", &mut checked.mail_domains),
            ("chatBridgeIds", &mut checked.chat_bridge_ids),
            ("passSites", &mut checked.pass_sites),
        ] {
            for item in items.drain(..) {
                refuse(&item, field, why);
            }
        }
        if !sip_domain.is_empty() {
            refuse(sip_domain, "sipDomain", why);
            sip_domain.clear();
        }
    }
    if !refused.is_empty() {
        tracing::warn!(
            "Edge node: local node {node}'s setup asked for {} items of a set this node's role ({}) has not; refused",
            refused.len(),
            role.as_str()
        );
    }
    refused
}

/// Apply local node `node`'s Configure: with `set_hosts` its host names become the request's (a name of another
/// node refused, one of its own not listed removed), each name on its own; the rest of the setup is kept on its
/// client row. The caller loads the host table again after.
///
/// # Errors
///
/// Returns why the request is refused whole (not input), or the database failed.
pub(crate) fn configure(
    factory: &ExecutionContextFactory,
    config: &EdgeConfig,
    node: &str,
    request: ConfigureRequest,
    linked: &[String],
) -> Result<ConfigureReply, Error> {
    let mut results = Vec::new();
    // E12, E16: the local node's SIP device domain, which the registrar takes its phones in (sip/owners.rs), so two
    // pairings' phones stay apart. A value that is not a domain is refused on its own, not the whole setup
    let mut sip_domain = match request.sip_domain.trim() {
        "" => String::new(),
        domain => match setup::check_host_name(domain) {
            Ok(domain) => domain,
            Err(why) => {
                tracing::warn!(
                    "Edge node: local node {node} sent SIP domain {domain}, which is not one ({why}); dropped"
                );
                results.push(HostSetting {
                    host_name: domain.to_string(),
                    mode: "sipDomain".to_string(),
                    error: format!("SIP domain {domain} is not a domain: {why}"),
                });
                String::new()
            }
        },
    };
    let mut checked = setup::check_setup(&setup_of(request))?;
    // only what this node's role offers (plans/archive/Edge-Node2.md §4.3, for_role): each item of a set it has not is refused
    results.extend(refuse_other_sets(
        moqui_core::edge::settings(factory).role,
        node,
        &mut checked,
        &mut sip_domain,
    ));
    if checked.set_hosts {
        let all = hosts::list(factory, None)?;
        let reserved = reserved_names(factory, config)
            .inspect_err(|err| {
                tracing::error!("Edge node: local node {node}'s host names were not checked, so none is taken: {err}");
            })
            .ok();
        let mut kept: Vec<String> = Vec::new();
        for host in &checked.hosts {
            let mut result = host_setting(host);
            let name = match setup::check_host_name(&host.host_name) {
                Ok(name) => name,
                Err(why) => {
                    result.error = why;
                    results.push(result);
                    continue;
                }
            };
            result.host_name = name.clone();
            let Some(reserved) = &reserved else {
                result.error = UNCHECKED.to_string();
                results.push(result);
                continue;
            };
            if setup::is_reserved(&name, reserved) {
                tracing::warn!("Edge node: local node {node} asked for {name}, a name of this edge node; refused");
                result.error = OWN.to_string();
                results.push(result);
                continue;
            }
            if all
                .iter()
                .any(|held| held.host_name == name && held.paired_node_id != node)
            {
                result.error = HELD.to_string();
                results.push(result);
                continue;
            }
            let saved = hosts::add(
                factory,
                &EdgeHostInfo {
                    host_name: name.clone(),
                    paired_node_id: node.to_string(),
                    mode_enum_id: host.mode_enum_id.clone(),
                    sticky_cookie: None,
                },
            );
            match saved {
                Ok(_) => kept.push(name),
                Err(err) => {
                    tracing::warn!("Edge node: local node {node}'s host {name} was not taken: {err}");
                    // a race with another node's add
                    result.error = if err.message().contains(HELD) {
                        HELD.to_string()
                    } else {
                        "the edge node could not take this name".to_string()
                    };
                }
            }
            results.push(result);
        }
        // an edge member's link name is kept from its Hello, not its pairing's Configure (plans/archive/Edge-Node2.md §4.7)
        let own = all
            .iter()
            .filter(|held| held.paired_node_id == node && held.mode_enum_id != moqui_core::edge::HOST_LINK_NAME);
        for old in own {
            if kept.contains(&old.host_name) || checked.hosts.iter().any(|host| host.host_name == old.host_name) {
                continue;
            }
            match hosts::remove(factory, &old.host_name) {
                Ok(_) => tracing::info!(
                    "Edge node: host {} of local node {node} removed by its setup",
                    old.host_name
                ),
                Err(err) => tracing::error!(
                    "Edge node: host {} of local node {node} was not removed: {err}",
                    old.host_name
                ),
            }
        }
    }
    let mut kept_setup = serde_json::json!({
        "mailDomains": checked.mail_domains,
        "chatBridgeIds": checked.chat_bridge_ids,
        "passSites": checked.pass_sites,
        "xmppDomain": checked.xmpp_domain,
        "sipDomain": sip_domain,
    });
    // an all-in-one node keeps its own items, and each pairing those it named first: each another holds is refused and
    // left out (§10; Edge-Node2 §4.1)
    results.extend(refuse_claimed_items(factory, node, &mut kept_setup)?);
    // what is kept, after any refusal
    let xmpp_domain = kept_setup["xmppDomain"].as_str().unwrap_or_default().to_string();
    let count = |field: &str| kept_setup[field].as_array().map_or(0, Vec::len);
    store::save_setup(factory, node, &kept_setup.to_string())?;
    tracing::info!(
        "Edge node: local node {node} set up: {} host names, {} mail domains, {} chat bridges, {} PASS sites, XMPP {}",
        if checked.set_hosts {
            checked.hosts.len().to_string()
        } else {
            "unchanged".to_string()
        },
        count("mailDomains"),
        count("chatBridgeIds"),
        count("passSites"),
        if xmpp_domain.is_empty() {
            "off"
        } else {
            xmpp_domain.as_str()
        }
    );
    // the registrar takes the kept domain's phones now (sip/mod.rs, `Engine::paired_changed`, told at once), so the
    // answer says it rather than what the engine took before; the local node keeps its SipNode row's realm from it
    // (dial.rs, `Dialer::note_configured`)
    crate::sip::pairings_changed();
    let mut offer = offer(factory, config, node, linked)?;
    if let Some(sip) = offer.sip.as_mut().filter(|sip| sip.available) {
        if let Some((domain, registrar)) = moqui_core::edge::sip::pairing_realm(factory, node, true) {
            sip.domain = domain;
            sip.registrar = registrar;
        }
    }
    Ok(ConfigureReply {
        offer: Some(offer),
        hosts: results,
    })
}

/// Whether a Configure is input this edge node takes, before anything is changed.
///
/// # Errors
///
/// Returns why it is refused.
pub(crate) fn request_check(request: &ConfigureRequest) -> Result<(), Error> {
    setup::check_setup(&setup_of(request.clone())).map(|_| ())
}

fn setup_of(request: ConfigureRequest) -> EdgeSetup {
    EdgeSetup {
        hosts: request
            .hosts
            .into_iter()
            .map(|host| EdgeHostInfo {
                host_name: host.host_name,
                paired_node_id: String::new(),
                mode_enum_id: host.mode,
                sticky_cookie: None,
            })
            .collect(),
        set_hosts: request.set_hosts,
        mail_domains: request.mail_domains,
        chat_bridge_ids: request.chat_bridge_ids,
        pass_sites: request.pass_sites,
        xmpp_domain: request.xmpp.map(|xmpp| xmpp.domain).unwrap_or_default(),
    }
}

/// A local node's Configure, from its setup.
pub(crate) fn request_of(setup: &EdgeSetup) -> ConfigureRequest {
    ConfigureRequest {
        hosts: setup.hosts.iter().map(host_setting).collect(),
        mail_domains: setup.mail_domains.clone(),
        chat_bridge_ids: setup.chat_bridge_ids.clone(),
        pass_sites: setup.pass_sites.clone(),
        set_hosts: setup.set_hosts,
        xmpp: (!setup.xmpp_domain.is_empty()).then(|| XmppSetup {
            domain: setup.xmpp_domain.clone(),
        }),
        sip_domain: own_sip_domain(),
    }
}

/// E12: the domain this node's phones register to through an all-in-one node (`sip-server@domain`), as a Configure sends it;
/// empty when unset or not a host name with a domain (logged), as the edge node would refuse it.
fn own_sip_domain() -> String {
    let domain = moqui_core::context::conf_env::setting("sip-server@domain");
    match domain.trim() {
        "" => String::new(),
        domain => setup::check_host_name(domain).unwrap_or_else(|why| {
            tracing::warn!(
                "Edge link: sip-server@domain {domain} is not a domain ({why}), so a Configure does not send it"
            );
            String::new()
        }),
    }
}

/// An offer as the local node's services see it.
pub(crate) fn offer_of(offer: Offer) -> EdgeOffer {
    let web = offer.web.unwrap_or_default();
    let mail = offer.mail.unwrap_or_default();
    let chat = offer.chat.unwrap_or_default();
    let pass = offer.pass.unwrap_or_default();
    let xmpp = offer.xmpp.unwrap_or_default();
    let calls = offer.calls.unwrap_or_default();
    let sip = offer.sip.unwrap_or_default();
    let ssh = offer.ssh.unwrap_or_default();
    // a port that is not one (0, or past u16 from a newer peer) is off
    let port = |port: u32| u16::try_from(port).unwrap_or(0);
    EdgeOffer {
        public_names: web.public_names,
        host_modes: web.modes,
        mail: MailOffer {
            available: mail.available,
            mta: mail.mta,
            listener: mail.listener,
            mx_host: mail.mx_host,
            bounce_domain: mail.bounce_domain,
            dkim_selector: mail.dkim_selector,
            dkim_record: mail.dkim_record,
            sender_addresses: mail.sender_addresses,
        },
        chat: ChatOffer {
            webhooks: chat.webhooks,
            public_url: chat.public_url,
        },
        pass: PassOffer {
            available: pass.available,
            client_id: pass.client_id,
        },
        xmpp: XmppOffer {
            available: xmpp.available,
            port: port(xmpp.port),
            tls_port: port(xmpp.tls_port),
            other_node: xmpp.other_node,
            needs_node: xmpp.needs_node,
            s2s_port: port(xmpp.s2s_port),
        },
        calls: CallsOffer {
            available: calls.available && !calls.media_address.is_empty(),
            media_address: calls.media_address,
            turn_urls: calls.turn_urls,
            other_nodes: calls.other_nodes,
        },
        sip: SipOffer {
            available: sip.available && !(sip.sip_address.is_empty() && sip.tls_address.is_empty()),
            sip_address: sip.sip_address,
            tls_address: sip.tls_address,
            domain: sip.domain,
            registrar: sip.registrar,
            trunks: sip
                .trunks
                .into_iter()
                .map(|trunk| SipTrunkState {
                    paired_node_id: String::new(),
                    voice_trunk_id: trunk.voice_trunk_id,
                    name: trunk.name,
                    state: trunk.state,
                    error: trunk.error,
                })
                .collect(),
            fallbacks: u64::from(sip.fallbacks),
            other_nodes: sip.other_nodes,
        },
        ssh: SshOffer {
            available: ssh.available && port(ssh.port) > 0,
            host: ssh.host,
            port: port(ssh.port),
        },
        not_available: offer.not_available,
        addresses: offer.addresses,
        node_hosts: offer
            .node_hosts
            .into_iter()
            .map(|host| EdgeHostInfo {
                host_name: host.host_name,
                paired_node_id: String::new(),
                mode_enum_id: host.mode,
                sticky_cookie: None,
            })
            .collect(),
    }
}

/// The edge node's answer to a Configure, as the local node's services see it.
pub(crate) fn configured_of(reply: ConfigureReply) -> Configured {
    Configured {
        offer: offer_of(reply.offer.unwrap_or_default()),
        hosts: reply
            .hosts
            .into_iter()
            .map(|host| HostResult {
                host_name: host.host_name,
                mode_enum_id: host.mode,
                error: host.error,
            })
            .collect(),
    }
}

#[cfg(test)]
#[path = "offer_tests.rs"]
mod tests;
