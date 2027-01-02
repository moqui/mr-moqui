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

//! Who holds a name, address, number, bridge or site (plans/archive/Edge-Node.md §10, E12; plans/archive/Edge-Node2.md §4.1,
//! E16). Ownership is exclusive: each item belongs to the server itself or to one paired node, and on a node with
//! several pairings to one of them. [`own_claim`] finds the server's own holder of an item and [`replica_claim`] the
//! paired node whose copies (its replicated sets, its Configure) hold it; [`pairing_claim`] the same among the other
//! pairings only. Configure and replication refuse what the server or another pairing holds (the first claim holds),
//! and the server's own setup refuses what a paired node holds, each with [`claimed_message`] naming the item to the
//! operator; a paired node is told only [`HELD_BY_ANOTHER`].
//!
//! A chat bridge id is the one item two pairings may share: ids come from separate databases, so a webhook goes by the
//! bridge id within the request's host name (`crate::service::chat_bridge_edge`), and only the server's own bridge
//! (on an all-in-one node) is exclusive. A mail domain is split by address, between the server and a pairing as
//! between two pairings; each address has one holder.
//!
//! The server's host names ([`own_host_names`]) are what a dedicated edge node already reserves (§5.7); an all-in-one
//! node adds its XMPP domain (`xmpp-server@domain` while `xmpp-server@enabled` is true) and `sip-server@domain`.

use std::collections::BTreeMap;

use moqui_lib::error::Error;
use moqui_lib::object::{to_plain_string, Value};

use crate::context::ExecutionContextFactory;
use crate::entity::{Condition, EntityFacade, EntityValue};
use crate::transaction::TransactionAttribute;

/// What kind of item a claim is of.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum ClaimKind {
    /// A public host name (an `EdgeHost` of a paired node), or a subdomain of the server's own.
    HostName,
    /// A mail address an account receives at: an `EmailAccount`'s or an `EmailIdentity`'s `emailAddress`.
    MailAddress,
    /// A `ChatBridge` by its `chatBridgeId`.
    ChatBridge,
    /// An XMPP domain: the server's `xmpp-server@domain`, a paired node's Configure `xmppDomain`.
    XmppDomain,
    /// A phone number in E.164: the server's `PhoneNumber`, a paired node's replicated `PhoneNumberFallback`.
    PhoneNumber,
    /// A SIP device domain (registrar realm): the server's `sip-server@domain`, a paired node's Configure `sipDomain`.
    SipDomain,
    /// An mr-pass site whose authority is a paired node: a paired node's Configure `passSites` (E16).
    PassSite,
}

impl ClaimKind {
    /// The item's name in a message.
    pub fn label(self) -> &'static str {
        match self {
            Self::HostName => "host name",
            Self::MailAddress => "mail address",
            Self::ChatBridge => "chat bridge",
            Self::XmppDomain => "XMPP domain",
            Self::PhoneNumber => "phone number",
            Self::SipDomain => "SIP domain",
            Self::PassSite => "PASS site",
        }
    }

    /// The kind's stable id, as a row keeps it (`EdgeReplicaConflict.claimKind`) and a service takes it.
    pub fn id(self) -> &'static str {
        match self {
            Self::HostName => "HostName",
            Self::MailAddress => "MailAddress",
            Self::ChatBridge => "ChatBridge",
            Self::XmppDomain => "XmppDomain",
            Self::PhoneNumber => "PhoneNumber",
            Self::SipDomain => "SipDomain",
            Self::PassSite => "PassSite",
        }
    }

    /// The kind of an [`id`](Self::id); `None` for another text.
    pub fn from_id(id: &str) -> Option<Self> {
        [
            Self::HostName,
            Self::MailAddress,
            Self::ChatBridge,
            Self::XmppDomain,
            Self::PhoneNumber,
            Self::SipDomain,
            Self::PassSite,
        ]
        .into_iter()
        .find(|kind| kind.id() == id.trim())
    }
}

/// The item a replicated record claims, by its entity: an `EmailAccount`'s or `EmailIdentity`'s address, a
/// `ChatBridge`'s id, a `PhoneNumberFallback`'s or a `PhoneNumber`'s number (the latter in `voiceTrunks`, E16). `None`
/// for a record that claims nothing (an `EmailServer`, a trunk, a group), or one with no key.
pub fn copy_claim(
    entity_name: &str,
    pk: &serde_json::Value,
    fields: &serde_json::Value,
) -> Option<(ClaimKind, String)> {
    let of = |value: &serde_json::Value, name: &str| {
        value[name]
            .as_str()
            .map(str::trim)
            .filter(|text| !text.is_empty())
            .map(str::to_string)
    };
    match entity_name {
        ACCOUNT | IDENTITY => of(fields, "emailAddress").map(|key| (ClaimKind::MailAddress, key)),
        BRIDGE => of(pk, "chatBridgeId").map(|key| (ClaimKind::ChatBridge, key)),
        FALLBACK | PHONE_NUMBER => of(pk, "phoneNumber").map(|key| (ClaimKind::PhoneNumber, key)),
        _ => None,
    }
}

/// What a paired node is told of an item another pairing holds: never which one (plans/archive/Edge-Node2.md §4.1).
pub const HELD_BY_ANOTHER: &str = "another node has this name";

/// An item of a paired node's Configure that the server or another pairing holds, so it was taken out of the setup
/// kept.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Refused {
    /// The setup's field it was in (`chatBridgeIds`, `mailDomains`, ..).
    pub field: &'static str,
    pub kind: ClaimKind,
    pub key: String,
    /// The holder, for the log ("the server's ChatBridge B1", "paired node local-b"); the paired node is told only
    /// the item, and for another pairing's only [`HELD_BY_ANOTHER`].
    pub holder: String,
    /// Another pairing holds it, not the server.
    pub by_pairing: bool,
}

/// What [`check_setup_claims`] found in a paired node's Configure.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct SetupClaims {
    /// The items refused, each taken out of the setup.
    pub refused: Vec<Refused>,
    /// The mail domains kept that the server also has receiving addresses in, with how many: the domain is split
    /// between the sides by address (§10), which is allowed and noted.
    pub shared_domains: Vec<(String, u64)>,
}

/// The fields of a kept setup (`EdgeClient.setupJson`) that name items one side holds, by kind: each a string or a
/// list of strings. `mailDomains` is checked by [`check_setup_claims`] on its own rule. A Configure names no phone
/// numbers: a paired node's numbers are its replicated `voiceFallbacks`, checked as replica conflicts.
const SETUP_ITEMS: [(&str, ClaimKind); 4] = [
    ("chatBridgeIds", ClaimKind::ChatBridge),
    ("xmppDomain", ClaimKind::XmppDomain),
    ("sipDomain", ClaimKind::SipDomain),
    ("passSites", ClaimKind::PassSite),
];

/// Whether two pairings may both hold an item of `kind`: a chat bridge id, which the request's host name tells apart
/// (see the module notes).
fn shared_between_pairings(kind: ClaimKind) -> bool {
    kind == ClaimKind::ChatBridge
}

/// On a node that takes links, take out of paired node `node`'s setup (the JSON kept on its `EdgeClient`) each item
/// another holder has: on an all-in-one node the server ([`own_claim`]: a chat bridge, its XMPP domain, its SIP domain,
/// a PASS site of its own `public-site` routes, and a mail domain the server holds whole), and on any such node another active pairing ([`pairing_claim`]: its XMPP
/// or SIP domain, its PASS sites; the first claim holds). A mail domain is split by address (§10): the server holds
/// one whole only as its own bounce domain (`mail-delivery@bounce-domain`, or a subdomain of it), and one it merely has
/// addresses in is kept and noted in [`SetupClaims::shared_domains`]; between pairings a domain is split the same way.
/// An item whose check fails is refused, logged, as the node cannot tell.
pub fn check_setup_claims(
    factory: &ExecutionContextFactory,
    facade: &EntityFacade,
    node: &str,
    setup: &mut serde_json::Value,
) -> SetupClaims {
    let all_in_one = super::settings(factory).all_in_one();
    let mut found = SetupClaims::default();
    let mut refuse = |field: &'static str, kind: ClaimKind, key: &str| -> bool {
        let own = if all_in_one {
            own_claim(factory, facade, kind, key)
        } else {
            Ok(None)
        };
        let (holder, by_pairing) = match own {
            Ok(Some(holder)) => (holder, false),
            Ok(None) if shared_between_pairings(kind) => return false,
            Ok(None) => match pairing_claim(facade, kind, key, Some(node)) {
                Ok(Some(other)) => (format!("paired node {other}"), true),
                Ok(None) => return false,
                Err(error) => {
                    tracing::error!(
                        "{} {key}: whether another pairing holds it could not be read, so it is refused: {error}",
                        kind.label()
                    );
                    ("another pairing (the check failed)".to_string(), true)
                }
            },
            Err(error) => {
                tracing::error!(
                    "{} {key}: whether the server holds it could not be read, so it is refused: {error}",
                    kind.label()
                );
                ("the server (the check failed)".to_string(), false)
            }
        };
        found.refused.push(Refused {
            field,
            kind,
            key: key.trim().to_string(),
            holder,
            by_pairing,
        });
        true
    };
    for (field, kind) in SETUP_ITEMS {
        match &mut setup[field] {
            serde_json::Value::String(key) if !key.trim().is_empty() => {
                if refuse(field, kind, key) {
                    key.clear();
                }
            }
            serde_json::Value::Array(keys) => {
                keys.retain(|key| !key.as_str().is_some_and(|key| refuse(field, kind, key)))
            }
            _ => {}
        }
    }
    let bounce = domain_property("mail-delivery@bounce-domain");
    if let serde_json::Value::Array(domains) = &mut setup["mailDomains"] {
        domains.retain(|domain| {
            let Some(name) = domain
                .as_str()
                .map(|name| name.trim().trim_end_matches('.').to_ascii_lowercase())
            else {
                return true;
            };
            if super::setup::is_reserved(&name, std::slice::from_ref(&bounce)) {
                found.refused.push(Refused {
                    field: "mailDomains",
                    kind: ClaimKind::MailAddress,
                    key: name,
                    holder: format!("the server's bounce domain {bounce}"),
                    by_pairing: false,
                });
                return false;
            }
            if !all_in_one {
                return true;
            }
            match own_domain_addresses(facade, &name) {
                Ok(0) => {}
                Ok(count) => found.shared_domains.push((name, count)),
                Err(error) => {
                    tracing::error!("mail domain {name}: the server's addresses in it could not be counted: {error}")
                }
            }
            true
        });
    }
    found
}

/// How many of the server's own hosted or shared accounts, not removed, have an address in `domain`.
fn own_domain_addresses(facade: &EntityFacade, domain: &str) -> Result<u64, Error> {
    let count = facade
        .find(ACCOUNT)?
        .condition(Condition::ignore_case(Condition::like(
            "emailAddress",
            Value::string(format!("%@{domain}")),
        )))
        .condition(Condition::is_in(
            "accountKindEnumId",
            RECEIVING_KINDS.iter().map(|kind| Value::string(*kind)).collect(),
        ))
        .condition(Condition::or(vec![
            Condition::is_null("statusId"),
            Condition::not_equals("statusId", Value::string("EasRemoved")),
        ]))
        .disable_authz()
        .count()?;
    Ok(u64::try_from(count).unwrap_or(0))
}

/// The replicated set of a paired node's mail recipients (MoquiDefaultConf.xml `<edge>`).
pub const MAIL_SET: &str = "mailRecipients";
/// The replicated set of a paired node's chat bridges.
pub const CHAT_SET: &str = "chatBridges";
/// The replicated set of a paired node's numbers' fallbacks: the numbers the replica knows of.
pub const FALLBACKS_SET: &str = "voiceFallbacks";
/// The replicated set of a paired node's trunks, which carries its numbers too (`PhoneNumber`, E16).
pub const TRUNKS_SET: &str = "voiceTrunks";

const ACCOUNT: &str = "moqui.basic.email.EmailAccount";
const IDENTITY: &str = "moqui.basic.email.EmailIdentity";
const SERVER: &str = "moqui.basic.email.EmailServer";
const BRIDGE: &str = "moqui.chat.ChatBridge";
const PHONE_NUMBER: &str = "moqui.call.PhoneNumber";
const FALLBACK: &str = "moqui.call.PhoneNumberFallback";
const EDGE_HOST: &str = "moqui.edge.EdgeHost";
const EDGE_CLIENT: &str = "moqui.edge.EdgeClient";
/// The account kinds the SMTP listener delivers to, as moqui-mail's delivery reads them.
const RECEIVING_KINDS: [&str; 2] = ["EakHosted", "EakShared"];
/// The field of an `EdgeReplicaValue` that holds the mail address its record claims, as [`mail_key`] gives it, encrypted
/// and found through its blind index.
pub(super) const MAIL_ADDRESS: &str = "mailAddress";
/// What [`MAIL_ADDRESS`] holds for an account or identity with no address. Empty is a copy from before the field
/// ([`index_mail_copies`]).
const NO_ADDRESS: &str = "-";
/// The longest text taken for a mail address: 64 characters, `@` and 255, which no mail server takes more than.
const MAX_ADDRESS: usize = 320;
/// How many copies [`index_mail_copies`] gives their address in one transaction.
const INDEX_PAGE: i64 = 500;

/// The message refusing `key` of `kind` because `holder` has it: "mail address ann@example.com is held by the
/// server's EmailAccount 100010".
pub fn claimed_message(kind: ClaimKind, key: &str, holder: &str) -> String {
    format!("{} {} is held by {holder}", kind.label(), key.trim())
}

/// The host part of an http(s) address, lower case.
pub fn url_host(url: &str) -> Option<String> {
    let rest = url.trim().split_once("://")?.1;
    let authority = rest.split(['/', '?', '#']).next()?;
    let host = authority.rsplit_once('@').map_or(authority, |(_, host)| host);
    let host = host.rsplit_once(':').map_or(host, |(name, port)| {
        if port.bytes().all(|byte| byte.is_ascii_digit()) {
            name
        } else {
            host
        }
    });
    Some(host.to_ascii_lowercase()).filter(|host| !host.is_empty())
}

fn property(name: &str) -> String {
    crate::context::conf_env::setting_or_property(name).trim().to_string()
}

/// A domain property in its normal form: lower case, no trailing dot; empty when unset.
fn domain_property(name: &str) -> String {
    property(name).trim_end_matches('.').to_ascii_lowercase()
}

/// This node's XMPP domain while its XMPP server is on ([`crate::comms::xmpp_domain`]), as names compare; empty otherwise.
fn own_xmpp_domain(factory: &ExecutionContextFactory) -> String {
    crate::comms::xmpp_domain(factory)
        .map(|domain| domain.trim_end_matches('.').to_ascii_lowercase())
        .unwrap_or_default()
}

/// The server's own host names, which no paired node may claim, nor their subdomains (§5.7): its web host, its SMTP
/// (MX) host, its bounce domain, the host of its chat address and its mr-pass sites' hosts; on an all-in-one node
/// also its `xmpp-server@domain` and `sip-server@domain`, and the domains of its own receiving accounts ([`own_mail_domains`]), so
/// a paired node cannot take a mail domain's apex or its `mta-sts.` and `autoconfig.` hosts. The edge link adds the
/// names its Hello gives. A mail domain split by address stays allowed in a setup's `mailDomains`.
///
/// # Errors
///
/// The server's mail domains cannot be read: the names are then not all known, so the caller takes no claim.
pub fn own_host_names(factory: &ExecutionContextFactory) -> Result<Vec<String>, Error> {
    let mut names: Vec<String> = [
        "webapp-list/webapp[webroot]@http-host",
        "smtp-server@hostname",
        "mail-delivery@bounce-domain",
    ]
    .iter()
    .map(|name| property(name))
    .collect();
    names.extend(url_host(&property(super::setup::CHAT_PUBLIC_URL)));
    names.extend(crate::screen::public_site_hosts(factory));
    if super::settings(factory).all_in_one() {
        names.push(own_xmpp_domain(factory));
        names.push(domain_property("sip-server@domain"));
        let unread = |why: String| Error::new(format!("the server's own mail domains could not be read: {why}"));
        let facade = factory.entity().ok_or_else(|| unread("no entity facade".to_string()))?;
        names.extend(own_mail_domains(&facade).map_err(|error| unread(error.to_string()).with_source(error))?);
    }
    names.retain(|name| !name.trim().is_empty());
    names.sort();
    names.dedup();
    Ok(names)
}

/// The domains, lower case, of the server's own accounts that receive mail ([`own_mail_address`]'s rule): hosted or
/// shared, not removed, with no incoming (IMAP or POP) server.
fn own_mail_domains(facade: &EntityFacade) -> Result<Vec<String>, Error> {
    let accounts = facade
        .find(ACCOUNT)?
        .condition(Condition::is_in(
            "accountKindEnumId",
            RECEIVING_KINDS.iter().map(|kind| Value::string(*kind)).collect(),
        ))
        .select_field("emailAddress")
        .select_field("accountKindEnumId")
        .select_field("statusId")
        .select_field("emailServerId")
        .disable_authz()
        .list()?;
    let mut domains = Vec::new();
    for row in accounts.values() {
        let address = text(row, "emailAddress");
        let Some((_, domain)) = address.trim().rsplit_once('@') else {
            continue;
        };
        let domain = domain.trim_end_matches('.').to_ascii_lowercase();
        if domain.is_empty() || domains.contains(&domain) || !receives(facade, row)? {
            continue;
        }
        domains.push(domain);
    }
    Ok(domains)
}

/// Whether account `row` receives mail on the server: a hosted or shared account, not removed, with no incoming (IMAP
/// or POP) server.
fn receives(facade: &EntityFacade, row: &EntityValue) -> Result<bool, Error> {
    if !RECEIVING_KINDS.contains(&text(row, "accountKindEnumId").as_str()) || text(row, "statusId") == "EasRemoved" {
        return Ok(false);
    }
    let server = text(row, "emailServerId");
    if server.is_empty() {
        return Ok(true);
    }
    let store_host = facade
        .find(SERVER)?
        .eq("emailServerId", Value::string(&server))
        .select_field("storeHost")
        .disable_authz()
        .one()?
        .map(|row| text(&row, "storeHost"))
        .unwrap_or_default();
    Ok(store_host.trim().is_empty())
}

fn text(row: &EntityValue, field: &str) -> String {
    row.get(field).map(to_plain_string).unwrap_or_default()
}

/// What of the server's own holds `key` of `kind`, for [`claimed_message`] ("the server's EmailAccount 100010"), or
/// `None` when the server holds no such item. A host name is held when it is one of [`own_host_names`] or a
/// subdomain of one; an XMPP domain when it is the server's ([`crate::comms::xmpp_domain`]) or a subdomain (`rooms.`,
/// `upload.`).
///
/// # Errors
///
/// Returns the database's error; the caller refuses the item then, as it cannot tell.
pub fn own_claim(
    factory: &ExecutionContextFactory,
    facade: &EntityFacade,
    kind: ClaimKind,
    key: &str,
) -> Result<Option<String>, Error> {
    let key = key.trim();
    if key.is_empty() {
        return Ok(None);
    }
    match kind {
        ClaimKind::HostName => {
            let name = key.trim_end_matches('.').to_ascii_lowercase();
            Ok(own_host_names(factory)?
                .into_iter()
                .find(|own| super::setup::is_reserved(&name, std::slice::from_ref(own)))
                .map(|own| format!("the server's host name {own}")))
        }
        ClaimKind::MailAddress => own_mail_address(facade, key),
        ClaimKind::ChatBridge => Ok(facade
            .find(BRIDGE)?
            .eq("chatBridgeId", Value::string(key))
            .select_field("chatBridgeId")
            .disable_authz()
            .one()?
            .map(|_| format!("the server's ChatBridge {key}"))),
        ClaimKind::XmppDomain => {
            let own = own_xmpp_domain(factory);
            let name = key.trim_end_matches('.').to_ascii_lowercase();
            Ok(super::setup::is_reserved(&name, std::slice::from_ref(&own))
                .then(|| format!("the server's XMPP domain {own}")))
        }
        ClaimKind::PhoneNumber => Ok(facade
            .find(PHONE_NUMBER)?
            .eq("phoneNumber", Value::string(key))
            .select_field("phoneNumber")
            .disable_authz()
            .one()?
            .map(|_| format!("the server's PhoneNumber {key}"))),
        ClaimKind::SipDomain => {
            let own = domain_property("sip-server@domain");
            let name = key.trim_end_matches('.').to_ascii_lowercase();
            Ok((!own.is_empty() && name == own).then(|| format!("the server's SIP domain {own}")))
        }
        // the server's own mr-pass sites (its `public-site` routes) are its own authority's: mr-pass runs a site no
        // pairing names in its local mode on an all-in-one node, so a pairing naming one would take it over
        ClaimKind::PassSite => Ok(crate::screen::public_site_ids(factory)
            .into_iter()
            .find(|own| own.eq_ignore_ascii_case(key))
            .map(|own| format!("the server's PASS site {own}"))),
    }
}

/// The server's account that receives mail at `address`: a hosted or shared account not removed and with no
/// incoming (IMAP or POP) server, by its address or one of its identities', in any case.
fn own_mail_address(facade: &EntityFacade, address: &str) -> Result<Option<String>, Error> {
    let receives = |row: &EntityValue| receives(facade, row);
    let address_is = || Condition::ignore_case(Condition::equals("emailAddress", Value::string(address)));
    let accounts = facade.find(ACCOUNT)?.condition(address_is()).disable_authz().list()?;
    for row in accounts.values() {
        if receives(row)? {
            return Ok(Some(format!(
                "the server's EmailAccount {}",
                text(row, "emailAccountId")
            )));
        }
    }
    let identities = facade
        .find(IDENTITY)?
        .condition(address_is())
        .select_field("emailIdentityId")
        .select_field("emailAccountId")
        .disable_authz()
        .list()?;
    for identity in identities.values() {
        let account_id = text(identity, "emailAccountId");
        if account_id.is_empty() {
            continue;
        }
        let account = facade
            .find(ACCOUNT)?
            .eq("emailAccountId", Value::string(&account_id))
            .disable_authz()
            .one()?;
        if let Some(account) = account {
            if receives(&account)? {
                return Ok(Some(format!(
                    "the server's EmailIdentity {} of EmailAccount {account_id}",
                    text(identity, "emailIdentityId")
                )));
            }
        }
    }
    Ok(None)
}

/// The paired node (its `pairedNodeId`) whose copies hold `key` of `kind`, or `None`. Read from what the server keeps
/// of each paired node while it is active (`EdgeClientActive`): a revoked node's rows are kept for a re-pair
/// (§5.2 "Unpair and revoke") but claim nothing until then.
/// - a host name: its `EdgeHost` rows (exact name), kept by a revoked node too, as the names stay reserved for it;
/// - a mail address: its replicated `mailRecipients` accounts and identities, in any case;
/// - a chat bridge: its replicated `chatBridges`;
/// - a phone number: its replicated `PhoneNumber` (in `voiceTrunks`, E16) or `PhoneNumberFallback` (`voiceFallbacks`);
/// - an XMPP or SIP domain: the `xmppDomain` or `sipDomain` of its last Configure (`EdgeClient.setupJson`);
/// - a PASS site: the `passSites` of its last Configure.
///
/// # Errors
///
/// Returns the database's error.
pub fn replica_claim(facade: &EntityFacade, kind: ClaimKind, key: &str) -> Result<Option<String>, Error> {
    pairing_claim(facade, kind, key, None)
}

/// [`replica_claim`] among the active pairings other than `except`: the other pairing that holds `key` of `kind`. What
/// a Configure or a replicated record of pairing `except` is refused for (the first claim holds).
///
/// # Errors
///
/// Returns the database's error.
pub fn pairing_claim(
    facade: &EntityFacade,
    kind: ClaimKind,
    key: &str,
    except: Option<&str>,
) -> Result<Option<String>, Error> {
    let key = key.trim();
    if key.is_empty() {
        return Ok(None);
    }
    if kind == ClaimKind::HostName {
        let name = key.trim_end_matches('.').to_ascii_lowercase();
        return Ok(facade
            .find(EDGE_HOST)?
            .eq("hostName", Value::string(&name))
            .select_field("pairedNodeId")
            .disable_authz()
            .one()?
            .map(|row| text(&row, "pairedNodeId"))
            .filter(|node| Some(node.as_str()) != except));
    }
    if kind == ClaimKind::MailAddress {
        index_mail_copies(facade)?;
    }
    let mut nodes = active_nodes(facade)?;
    nodes.retain(|node| Some(node.as_str()) != except);
    claim_among(facade, kind, key, &nodes)
}

/// The first of `nodes` (active pairings, in order) whose copies or Configure hold `key` of `kind`; not for a host
/// name, which [`pairing_claim`] reads from its own row. Of a mail address the caller has run [`index_mail_copies`], before
/// its transaction.
///
/// # Errors
///
/// Returns the database's error, or that the copies' mail addresses are not all indexed yet.
pub fn claim_among(
    facade: &EntityFacade,
    kind: ClaimKind,
    key: &str,
    nodes: &[String],
) -> Result<Option<String>, Error> {
    let key = key.trim();
    if key.is_empty() || nodes.is_empty() {
        return Ok(None);
    }
    match kind {
        ClaimKind::HostName => Ok(pairing_claim(facade, kind, key, None)?.filter(|node| nodes.contains(node))),
        ClaimKind::MailAddress => {
            if !mail_copies_indexed(facade) {
                return Err(Error::new(
                    "the mail addresses of the paired nodes' copies are not all indexed yet",
                ));
            }
            let Some(address) = mail_key(key) else {
                return Ok(None);
            };
            Ok(facade
                .find(super::replica::VALUE)?
                .eq("setName", Value::string(MAIL_SET))
                .eq(MAIL_ADDRESS, Value::string(address))
                .condition(Condition::is_in(
                    "pairedNodeId",
                    nodes.iter().map(Value::string).collect(),
                ))
                .select_field("pairedNodeId")
                .order_by("pairedNodeId", false)
                .limit(1)
                .disable_authz()
                .list()?
                .values()
                .first()
                .map(|row| text(row, "pairedNodeId")))
        }
        ClaimKind::ChatBridge => keyed_copy(facade, nodes, CHAT_SET, BRIDGE, "chatBridgeId", key),
        ClaimKind::PhoneNumber => {
            // a number of a pairing's trunks (E16), or one with a fallback; the first pairing in order with either
            for node in nodes {
                let one = std::slice::from_ref(node);
                if keyed_copy(facade, one, TRUNKS_SET, PHONE_NUMBER, "phoneNumber", key)?.is_some()
                    || keyed_copy(facade, one, FALLBACKS_SET, FALLBACK, "phoneNumber", key)?.is_some()
                {
                    return Ok(Some(node.clone()));
                }
            }
            Ok(None)
        }
        ClaimKind::XmppDomain => setup_claim(facade, nodes, "xmppDomain", key),
        ClaimKind::SipDomain => setup_claim(facade, nodes, "sipDomain", key),
        ClaimKind::PassSite => setup_claim(facade, nodes, "passSites", key),
    }
}

/// A mail address as the copies are found by it: trimmed, in lower case. None for a text that is no address.
fn mail_key(address: &str) -> Option<String> {
    let address = address.trim();
    (address.contains('@') && address.len() <= MAX_ADDRESS).then(|| address.to_ascii_lowercase())
}

/// The [`MAIL_ADDRESS`] of a copy of `entity_name`'s record with `fields`: null for a record that is no account or identity.
pub(super) fn copy_mail_address(entity_name: &str, fields: &serde_json::Value) -> Value {
    if entity_name != ACCOUNT && entity_name != IDENTITY {
        return Value::Null;
    }
    let address = fields["emailAddress"].as_str().and_then(mail_key);
    Value::string(address.unwrap_or_else(|| NO_ADDRESS.to_string()))
}

/// Whether every copy's [`MAIL_ADDRESS`] is known to be set in this process ([`index_mail_copies`]).
#[derive(Default)]
struct MailCopiesIndexed(bool);

fn mail_copies_indexed(facade: &EntityFacade) -> bool {
    facade.with_slot_read(MailCopiesIndexed::default, |indexed| indexed.0)
}

/// Give the copies of accounts and identities from before the field their [`MAIL_ADDRESS`], once in this process: after
/// it a claim looks its address up. In transactions of their own, a page each, so a caller runs it before one that
/// writes copies.
///
/// # Errors
///
/// A copy cannot be read or written: no mail address is checked until a later run reads them all.
pub(super) fn index_mail_copies(facade: &EntityFacade) -> Result<(), Error> {
    if mail_copies_indexed(facade) {
        return Ok(());
    }
    let value = super::replica::VALUE;
    let mut given = 0_usize;
    loop {
        let page = facade
            .transactions_for(value)?
            .run(TransactionAttribute::ForceNew, None, || {
                let rows = facade
                    .find(value)?
                    .eq("setName", Value::string(MAIL_SET))
                    .condition(Condition::is_in(
                        "entityName",
                        vec![Value::string(ACCOUNT), Value::string(IDENTITY)],
                    ))
                    .condition(Condition::is_null(MAIL_ADDRESS))
                    .limit(INDEX_PAGE)
                    .disable_authz()
                    .list()?;
                for row in rows.values() {
                    let fields = serde_json::from_str(&text(row, "fieldsJson")).unwrap_or_default();
                    let mut address = facade.make_value(value)?;
                    for key in ["pairedNodeId", "setName", "entityName", "pkHash"] {
                        address.set(key, row.get(key).cloned().unwrap_or(Value::Null));
                    }
                    address.set(MAIL_ADDRESS, copy_mail_address(&text(row, "entityName"), &fields));
                    address.update(facade)?;
                }
                Ok(rows.values().len())
            })?;
        if page == 0 {
            break;
        }
        given += page;
    }
    if given > 0 {
        tracing::info!("Edge replication: {given} copies of mail accounts and identities were given their address");
    }
    facade.with_slot(MailCopiesIndexed::default, |indexed| indexed.0 = true);
    Ok(())
}

/// The paired nodes that are active (`EdgeClientActive`), in id order.
pub fn active_nodes(facade: &EntityFacade) -> Result<Vec<String>, Error> {
    Ok(facade
        .find(EDGE_CLIENT)?
        .eq("statusId", Value::string("EdgeClientActive"))
        .select_field("pairedNodeId")
        .order_by("pairedNodeId", false)
        .disable_authz()
        .list()?
        .values()
        .iter()
        .map(|row| text(row, "pairedNodeId"))
        .collect())
}

/// The first of `nodes` whose copy in `set` of `entity`'s record with the one key field `field` = `key` exists.
fn keyed_copy(
    facade: &EntityFacade,
    nodes: &[String],
    set: &str,
    entity: &str,
    field: &str,
    key: &str,
) -> Result<Option<String>, Error> {
    let pk = BTreeMap::from([(field.to_string(), key.to_string())]);
    for node in nodes {
        if super::replica::get_value(facade, Some(node), set, entity, &pk)?.is_some() {
            return Ok(Some(node.clone()));
        }
    }
    Ok(None)
}

/// A setup field's names, in normal form (trimmed, lower case, no trailing dot): a string or a list of strings.
fn setup_names(setup: &serde_json::Value, field: &str) -> Vec<String> {
    let normal = |name: &str| name.trim().trim_end_matches('.').to_ascii_lowercase();
    match &setup[field] {
        serde_json::Value::String(name) => vec![normal(name)],
        serde_json::Value::Array(names) => names.iter().filter_map(|name| name.as_str()).map(normal).collect(),
        _ => Vec::new(),
    }
}

/// The first of `nodes` whose last Configure set `field` (a domain, or a list of PASS sites) to `key`, in any case.
fn setup_claim(facade: &EntityFacade, nodes: &[String], field: &str, key: &str) -> Result<Option<String>, Error> {
    let name = key.trim().trim_end_matches('.').to_ascii_lowercase();
    if name.is_empty() {
        return Ok(None);
    }
    for (node, setup) in setups(facade)? {
        if nodes.contains(&node) && setup_names(&setup, field).contains(&name) {
            return Ok(Some(node));
        }
    }
    Ok(None)
}

/// The kept setup of each active pairing (`EdgeClient.setupJson`, an empty object when it has none), in id order.
///
/// # Errors
///
/// Returns the database's error.
pub fn setups(facade: &EntityFacade) -> Result<Vec<(String, serde_json::Value)>, Error> {
    let clients = facade
        .find(EDGE_CLIENT)?
        .eq("statusId", Value::string("EdgeClientActive"))
        .select_field("pairedNodeId")
        .select_field("setupJson")
        .order_by("pairedNodeId", false)
        .disable_authz()
        .list()?;
    Ok(clients
        .values()
        .iter()
        .map(|client| {
            let setup = serde_json::from_str(&text(client, "setupJson")).unwrap_or_else(|_| serde_json::json!({}));
            (text(client, "pairedNodeId"), setup)
        })
        .collect())
}

#[cfg(test)]
#[path = "claims_tests.rs"]
mod tests;
