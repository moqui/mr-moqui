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

//! Mail through an edge node (plans/archive/Edge-Node.md §5.4, E5a): the link's queue carries it, the message itself as the
//! item's content.
//!
//! - **In** (kind `mail`): the edge node's SMTP listener (moqui-host `smtp.rs`, its queue backend) answers `RCPT TO`
//!   from the replicated set `mailRecipients` ([`super::delivery::RecipientMap`]) and queues each message with its
//!   envelope and recipient addresses ([`inbound_item`]). The local node's `deliver#EdgeMail` resolves the addresses
//!   again from its own accounts, never the edge node's, and delivers it as the listener does
//!   ([`super::delivery::deliver`]); its Message-ID check makes a redelivery do nothing.
//! - **Out** (kind `mailOut`): a message sent through an `EmailServer` whose `smtpHost` is `edge:` is queued for the
//!   edge node instead ([`enqueue_outbound`]), so a send does not wait on or fail with the link; it is Sent once
//!   queued. The edge node's `deliver#EdgeOutboundMail` relays it to the MTA beside it (Postfix at
//!   `mail-delivery@relay-host` and `mail-delivery@relay-port`, which signs it with DKIM through Rspamd and delivers it to the
//!   MX), with the envelope sender `bounce+<item id>.<tag>@<mail-delivery@bounce-domain>` (VERP, [`bounce_address`])
//!   when that is set. A relay that
//!   cannot be reached, answers 4xx or drops the connection answers `retryLater`: the item waits, not counted, to the
//!   end of the retention period. An answer, accepted or refused with 5xx, goes back as kind `mailStatus` for the
//!   `mailOut` item, queued in a transaction of its own right after the relay, so a later failure never relays twice.
//!   With the MTA in moqui (E5b, `mail-delivery@mta` `moqui`, the default) the message is DKIM-signed and recorded for MX
//!   delivery in the item's transaction instead ([`super::mx`]), which sends the `mailStatus` answers.
//! - **Bounces after the relay**: a delivery status notification (RFC 3464) to the VERP address comes back to the edge
//!   node's listener, which takes it only for a `mailOut` item it received from a paired node and only with the tag
//!   this node made for it ([`bounce_scope`]), reads it ([`parse_dsn`]) and queues a `mailStatus` for that item
//!   ([`dsn_status_item`]) instead of mail. Every copy of the message carries its VERP address, so a report is never
//!   taken as the item's bounce: it names as not delivered only the recipients it reports failed that the address was
//!   for (the MTA in moqui gives each recipient domain its own tag), and the message stays Sent (SEC-MAIL-91).
//! - **Status** (kind `mailStatus`): `note#EdgeMailStatus` on the local node finds its own `mailOut` item by id, never
//!   by what the edge node names, and puts a refused message still Sent back in its account's Outbox (`ES_READY` with
//!   `sendError`), or marks a template's message `ES_BOUNCED`. A `mailOut` item that fails for good on the local node
//!   (unpairing, the retention period) does the same through `fail#EdgeOutboundMail`, its kind's failed-service.
//!
//! Each handler runs as `_EDGE_` in the transaction of the item's receipt, and checks the node's role: the local node
//! does not relay, and the edge node does not deliver to accounts.

use std::collections::BTreeMap;
use std::sync::Arc;
use std::time::Duration;

use moqui_core::context::{Error, ExecutionContext, ExecutionContextFactory};
use moqui_core::edge::queue::{self, NewItem};
use moqui_core::entity::EntityFacade;
use moqui_core::service::util::{field_text, param_text};
use moqui_lib::error::Error as LibError;
use moqui_lib::object::Value;

use super::implementation::find_one;

/// The queue kind of a message the edge node received, for the local node.
pub const KIND_IN: &str = "mail";
/// The queue kind of a message the local node sends through its edge node.
pub const KIND_OUT: &str = "mailOut";
/// The queue kind of the edge node's answer to a `mailOut`.
pub const KIND_STATUS: &str = "mailStatus";
/// The replicated set the edge node answers `RCPT TO` from.
pub const RECIPIENT_SET: &str = "mailRecipients";
/// The `smtpHost` of an `EmailServer` that sends through the edge node.
pub const EDGE_HOST: &str = "edge:";
/// How long the relay to the MTA beside the edge node may take.
const RELAY_TIMEOUT: Duration = Duration::from_secs(30);
/// The longest one relay session takes, its commands and the message together (SEC-MAIL-83).
const RELAY_SESSION: Duration = Duration::from_secs(10 * 60);
/// The local part of a VERP envelope sender, before the `mailOut` item's id.
const BOUNCE_PREFIX: &str = "bounce+";
/// The label of the key of a VERP address's tag, derived from the session cookie key, so the tag is no session's.
const BOUNCE_TAG_LABEL: &str = "moqui mail bounce address v1";
/// Bytes of the HMAC kept in a VERP address's tag: 80 bits, 20 hex digits, so `bounce+<uuid>.<tag>` is 64 characters.
const BOUNCE_TAG_BYTES: usize = 10;

const MESSAGE: &str = "moqui.basic.email.EmailMessage";

/// The result of a handler that cannot apply its item now for a reason that is not the item's: the queue rolls it
/// back and tries it again, not counted (`moqui_core::edge::queue::apply`).
fn retry_later(reason: String) -> BTreeMap<String, Value> {
    tracing::warn!("{reason}; the item waits for another try");
    BTreeMap::from([("retryLater".to_string(), Value::string(reason))])
}

/// The domain of the VERP envelope sender of relayed mail (`mail-delivery@bounce-domain`), empty for none: then the
/// message's own sender gets the remote MX's bounces.
#[must_use]
pub fn bounce_domain() -> String {
    moqui_core::context::conf_env::setting("mail-delivery@bounce-domain")
        .trim()
        .to_ascii_lowercase()
}

/// The tag of `mailOut` item `item`'s VERP address for recipient domain `scope` (empty: every recipient): a keyed MAC
/// of both, so only this node makes the address of an item, and a domain's recipients see only their domain's.
///
/// # Errors
///
/// Returns an error when the session cookie key is not set or not usable.
pub fn bounce_tag(item: &str, scope: &str) -> Result<String, LibError> {
    let keys = bounce_keys()?;
    Ok(tag_under(keys.signing_key(), item, scope))
}

/// The bounce tag keys: the keyring's `bounce-tag` versions (plans/archive/Sealed-Secrets.md S2), else the key derived from the
/// session cookie key.
fn bounce_keys() -> Result<moqui_core::seal::keyring::SigningKeys, LibError> {
    moqui_core::user::purpose_keys(moqui_core::seal::keyring::BOUNCE_TAG, BOUNCE_TAG_LABEL)
        .map_err(|err| LibError::new(err.message()))
}

fn tag_under(key: &[u8], item: &str, scope: &str) -> String {
    let mac = moqui_lib::sigv4::hmac(
        key,
        &format!("{}\n{}", item.to_ascii_lowercase(), scope.trim().to_ascii_lowercase()),
    );
    mac[..BOUNCE_TAG_BYTES]
        .iter()
        .map(|byte| format!("{byte:02x}"))
        .collect()
}

/// Whether `tag` is `item`'s tag for `scope` under a bounce key version that still verifies (a bounce of mail sent
/// before a rotation), compared in constant time.
pub fn bounce_tag_matches(item: &str, scope: &str, tag: &str) -> bool {
    let Ok(keys) = bounce_keys() else {
        return false;
    };
    let matched = keys
        .verifying()
        .any(|(_, key)| moqui_lib::codec::constant_time_eq(tag_under(key, item, scope).as_bytes(), tag.as_bytes()));
    matched
}

/// The VERP envelope sender of `mailOut` item `item` for recipient domain `scope` (empty for every recipient):
/// `bounce+<item>.<tag>@<bounce_domain>` ([`bounce_tag`]).
///
/// # Errors
///
/// Returns an error when the tag's key cannot be had.
pub fn bounce_address(item: &str, scope: &str, bounce_domain: &str) -> Result<String, LibError> {
    Ok(format!(
        "{BOUNCE_PREFIX}{item}.{}@{bounce_domain}",
        bounce_tag(item, scope)?
    ))
}

/// The parts of a VERP address, not yet checked against the items ([`bounce_scope`]).
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct BounceAddress {
    /// The `mailOut` item id, in lower case.
    pub item: String,
    /// The tag, in lower case.
    pub tag: String,
}

/// The item and tag of a VERP address `bounce+<id>.<tag>@<domain>` of `domain`, or none.
#[must_use]
pub fn bounce_item_id(address: &str, domain: &str) -> Option<BounceAddress> {
    if domain.is_empty() {
        return None;
    }
    let (local, at) = address.trim().rsplit_once('@')?;
    if !at.eq_ignore_ascii_case(domain) {
        return None;
    }
    let rest = local
        .get(..BOUNCE_PREFIX.len())?
        .eq_ignore_ascii_case(BOUNCE_PREFIX)
        .then(|| &local[BOUNCE_PREFIX.len()..])?;
    let (id, tag) = rest.rsplit_once('.')?;
    let plain = !id.is_empty() && id.len() <= 64 && id.chars().all(|ch| ch.is_ascii_alphanumeric() || ch == '-');
    let tagged = tag.len() == 2 * BOUNCE_TAG_BYTES && tag.chars().all(|ch| ch.is_ascii_hexdigit());
    (plain && tagged).then(|| BounceAddress {
        item: id.to_ascii_lowercase(),
        tag: tag.to_ascii_lowercase(),
    })
}

/// What a VERP address with a right tag is for: its item, the recipient domain it was made for (empty: every
/// recipient, the relay's), and that domain's recipients as recorded for delivery (empty: none, so no report counts).
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct BounceScope {
    pub item: String,
    pub domain: String,
    pub recipients: Vec<String>,
}

/// The scope of `address` (SEC-MAIL-91): its tag checked, in constant time, against the tag of every recipient domain
/// the item was recorded for by the MTA in moqui, and against the whole item's; none for a wrong tag.
///
/// # Errors
///
/// Returns an error when the delivery rows cannot be read.
#[cfg(feature = "imap")]
pub fn bounce_scope(facade: &EntityFacade, address: &BounceAddress) -> Result<Option<BounceScope>, LibError> {
    // under each bounce key version that still verifies: mail sent before a rotation bounces later
    let matches = |scope: &str| bounce_tag_matches(&address.item, scope, &address.tag);
    let rows = facade
        .find(super::mx::DELIVERY)?
        .eq("queueItemId", Value::string(&address.item))
        .disable_authz()
        .list()?;
    let mut domains: Vec<(String, Vec<String>)> = Vec::new();
    for row in rows.values() {
        domains.push((field_text(row, "domain"), super::mx::envelope_of(row)));
    }
    if matches("") {
        return Ok(Some(BounceScope {
            item: address.item.clone(),
            domain: String::new(),
            recipients: domains.into_iter().flat_map(|(_, recipients)| recipients).collect(),
        }));
    }
    Ok(domains
        .into_iter()
        .find(|(domain, _)| !domain.is_empty() && matches(domain))
        .map(|(domain, recipients)| BounceScope {
            item: address.item.clone(),
            domain,
            recipients,
        }))
}

/// What a delivery status notification says of its recipients: the worst action (`failed` over `delayed`), with each
/// such recipient's status and diagnostic.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct DsnReport {
    /// `failed`, `delayed`, or empty when no recipient failed or was delayed (a `delivered` or `relayed` report).
    pub action: String,
    /// `Final-Recipient`, `Status` and `Diagnostic-Code` of each such recipient, for the message's send error.
    pub detail: String,
    /// Each such recipient: its action, its `Final-Recipient` address (the type before `;` taken off) and its detail.
    pub recipients: Vec<DsnRecipient>,
}

/// One failed or delayed recipient of a [`DsnReport`].
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct DsnRecipient {
    pub action: String,
    /// The `Final-Recipient` address.
    pub address: String,
    /// The `Original-Recipient` address, when the report has one.
    pub original: String,
    /// The `Status` code (`5.1.1`), digits and dots only.
    pub status: String,
    pub detail: String,
}

/// Read a delivery status notification (RFC 3464): the `message/delivery-status` part of a `multipart/report`, its
/// per-recipient field groups. None when the message has no such part.
#[must_use]
pub fn parse_dsn(raw: &[u8]) -> Option<DsnReport> {
    let text = String::from_utf8_lossy(raw);
    let lower = text.to_ascii_lowercase();
    let at = lower.find("message/delivery-status")?;
    // the part's own header ends at its first empty line; its body is field groups separated by empty lines, up to
    // the next boundary
    let rest = text.get(at..)?.replace("\r\n", "\n");
    let (_, body) = rest.split_once("\n\n")?;
    let body = body.split("\n--").next().unwrap_or(body);
    let mut report = DsnReport::default();
    let mut details = Vec::new();
    for fields in super::report::field_groups(body) {
        let field = |name: &str| {
            fields
                .iter()
                .find(|(field, _)| field == name)
                .map(|(_, value)| value.clone())
                .unwrap_or_default()
        };
        let action = field("action").to_ascii_lowercase();
        if action != "failed" && action != "delayed" {
            continue;
        }
        if report.action != "failed" {
            report.action.clone_from(&action);
        }
        let final_recipient = field("final-recipient");
        let detail = [final_recipient.clone(), field("status"), field("diagnostic-code")]
            .into_iter()
            .filter(|part| !part.is_empty())
            .collect::<Vec<_>>()
            .join("; ");
        let bare = |typed: &str| {
            typed
                .rsplit_once(';')
                .map_or(typed, |(_, address)| address)
                .trim()
                .trim_start_matches('<')
                .trim_end_matches('>')
                .to_string()
        };
        let status: String = field("status")
            .chars()
            .take_while(|ch| ch.is_ascii_digit() || *ch == '.')
            .take(12)
            .collect();
        details.push(detail.clone());
        report.recipients.push(DsnRecipient {
            action,
            address: bare(&final_recipient),
            original: bare(&field("original-recipient")),
            status,
            detail,
        });
    }
    report.detail = details.join(" | ");
    Some(report)
}

/// The recipients of `scope` that `report` says failed (`action` `failed`) or were delayed, each as recorded, with its
/// status code: a report counts only for a `Final-Recipient` or `Original-Recipient` the address was recorded for
/// (SEC-MAIL-91), never one it names alone.
#[must_use]
pub fn reported_recipients(scope: &BounceScope, report: &DsnReport, action: &str) -> Vec<(String, String)> {
    let mut out: Vec<(String, String)> = Vec::new();
    for entry in report.recipients.iter().filter(|entry| entry.action == action) {
        let recorded = scope
            .recipients
            .iter()
            .map(|recipient| recipient.trim())
            .find(|recipient| {
                recipient.eq_ignore_ascii_case(&entry.address)
                    || (!entry.original.is_empty() && recipient.eq_ignore_ascii_case(&entry.original))
            });
        if let Some(recorded) = recorded {
            if !out.iter().any(|(seen, _)| seen.eq_ignore_ascii_case(recorded)) {
                out.push((recorded.to_string(), entry.status.clone()));
            }
        }
    }
    out
}

/// The `mailStatus` item for the local node's `mailOut` item of `scope`, from a delivery status notification to its
/// VERP address, or none when it reports no failed or delayed recipient the address was recorded for
/// ([`reported_recipients`]). `all_failed`: every recipient recorded for the item has now been reported failed
/// ([`dsn_status`]), and the item is `bounced` (`late`, which marks the message `ES_BOUNCED`); else the failed are
/// `partial`, which leaves the message Sent with them in its send error, and the delayed `delayed`, which is logged.
/// The reply names each recorded address with its status code, nothing of the report's own text. Keyed by the item
/// and the reply, so the MTA's retry of the same notification is one item.
#[must_use]
pub fn dsn_status_item(scope: &BounceScope, report: &DsnReport, all_failed: bool) -> Option<NewItem> {
    let named = |list: Vec<(String, String)>| {
        list.into_iter()
            .map(|(address, status)| {
                if status.is_empty() {
                    address
                } else {
                    format!("{address} ({status})")
                }
            })
            .collect::<Vec<_>>()
            .join(", ")
    };
    let failed = reported_recipients(scope, report, "failed");
    let delayed = reported_recipients(scope, report, "delayed");
    let (status, detail) = match (failed.is_empty(), delayed.is_empty()) {
        (false, _) if all_failed => ("bounced", named(failed)),
        (false, _) => ("partial", named(failed)),
        (true, false) => ("delayed", named(delayed)),
        (true, true) => return None,
    };
    let mail_out_id = scope.item.as_str();
    let key = moqui_lib::json::canonical_sha256(&serde_json::json!([mail_out_id, status, detail]));
    Some(NewItem {
        kind: KIND_STATUS.to_string(),
        conversation_key: format!("mailStatus:{mail_out_id}"),
        idempotency_key: format!("dsn:{key}"),
        payload: Some(
            serde_json::json!({"queueItemId": mail_out_id, "status": status, "reply": detail, "late": true})
                .to_string(),
        ),
        content: None,
        content_location: None,
    })
}

/// The `mailStatus` item of a delivery status notification `raw` to a VERP address of `scope` ([`dsn_status_item`]):
/// its failed recipients are marked on the item's delivery rows first, so a report that makes every recorded
/// recipient failed, with the ones before, bounces the message. None for mail that is no such report. In the caller's
/// transaction.
///
/// # Errors
///
/// Returns why when the delivery rows could not be read or written.
#[cfg(feature = "imap")]
pub fn dsn_status(facade: &EntityFacade, scope: &BounceScope, raw: &[u8]) -> Result<Option<NewItem>, LibError> {
    let Some(report) = parse_dsn(raw) else {
        return Ok(None);
    };
    let failed: Vec<String> = reported_recipients(scope, &report, "failed")
        .into_iter()
        .map(|(address, _)| address)
        .collect();
    let all_failed = !failed.is_empty() && super::mx::note_failed(facade, &scope.item, &failed)?;
    Ok(dsn_status_item(scope, &report, all_failed))
}

/// Whether an `EmailServer`'s `smtpHost` sends through the edge node.
#[must_use]
pub fn is_edge_host(host: &str) -> bool {
    host.trim().eq_ignore_ascii_case(EDGE_HOST)
}

fn current_factory() -> Result<Arc<ExecutionContextFactory>, LibError> {
    ExecutionContext::with_current(|ec| Arc::clone(ec.factory()))
        .ok_or_else(|| LibError::new("edge mail needs an execution context"))
}

/// Whether this node is the edge end of a link (an edge or all-in-one node), as its edge conf was read (per factory,
/// so the two servers of a test process keep their own roles).
fn on_edge_node(factory: &ExecutionContextFactory) -> bool {
    moqui_core::edge::settings(factory).takes_links()
}

/// The item's content: the message, where the receiver kept it.
fn content(parameters: &BTreeMap<String, Value>) -> Result<Vec<u8>, LibError> {
    let location = param_text(parameters, "contentLocation");
    if location.is_empty() {
        return Err(LibError::new(format!(
            "edge queue item {} has no message",
            param_text(parameters, "queueItemId")
        )));
    }
    current_factory()?
        .resource()
        .location_bytes(&location)?
        .ok_or_else(|| LibError::new(format!("the message of an edge queue item, {location}, is not there")))
}

fn payload(parameters: &BTreeMap<String, Value>) -> Result<serde_json::Value, LibError> {
    let text = param_text(parameters, "payload");
    serde_json::from_str(&text).map_err(|err| {
        LibError::new(format!(
            "edge queue item {} has a payload that is not JSON: {err}",
            param_text(parameters, "queueItemId")
        ))
    })
}

fn json_text(value: &serde_json::Value, name: &str) -> String {
    value[name].as_str().unwrap_or_default().to_string()
}

// ---- in: the edge node's listener to the local node's accounts ----

/// The queue item of a message the edge node's listener took, for the local node: its envelope and recipient
/// addresses with their DSN parameters as the payload (never account ids: the local node resolves them again), the
/// message as content. The idempotency key is a hash of the message itself with the envelope sender and the
/// recipients, so the gateway's retry of a message the listener had queued is the same item, and only that: a message
/// that names a known Message-ID is another item, which the local node's own Message-ID check then judges as a normal
/// node's listener does (SEC-MAIL-87). The conversation key is `conversation`, the recipient's mailbox.
#[cfg(feature = "imap")]
#[must_use]
pub fn inbound_item(
    raw: Vec<u8>,
    envelope: &super::delivery::Envelope,
    recipients: &[super::delivery::RecipientDsn],
    conversation: &str,
) -> NewItem {
    inbound_item_trusting(
        raw,
        envelope,
        recipients,
        conversation,
        &super::delivery::Options::default(),
    )
}

/// [`inbound_item`] with what the edge node's listener trusts (`trusted`): its authserv-id and spam verdict fields, which
/// the local node then trusts for this message, so the edge node's own `Authentication-Results` (the MTA in moqui) is
/// kept whatever the local node's `smtp-server@authserv-id` is.
#[cfg(feature = "imap")]
#[must_use]
pub fn inbound_item_trusting(
    raw: Vec<u8>,
    envelope: &super::delivery::Envelope,
    recipients: &[super::delivery::RecipientDsn],
    conversation: &str,
    trusted: &super::delivery::Options,
) -> NewItem {
    let payload = serde_json::json!({
        "authservId": trusted.authserv_id,
        "spamHeaders": trusted.spam_headers,
        "mailFrom": envelope.mail_from,
        "helo": envelope.helo,
        "clientIp": envelope.client_ip,
        "protocol": envelope.protocol,
        "sessionId": envelope.session_id,
        "hostname": envelope.hostname,
        "dsnRet": envelope.dsn_ret,
        "dsnEnvid": envelope.dsn_envid,
        "recipients": recipients
            .iter()
            .map(|recipient| serde_json::json!({
                "address": recipient.address,
                "notify": recipient.notify,
                "original": recipient.original,
            }))
            .collect::<Vec<_>>(),
    });
    // the message's own hash, never its Message-ID alone: a known id must not stand for whatever comes with it
    let identity = {
        use sha2::Digest as _;
        format!("sha256:{}", moqui_lib::codec::hex_encode(&sha2::Sha256::digest(&raw)))
    };
    let sender = envelope.mail_from.trim().to_lowercase();
    let mut addresses: Vec<String> = recipients
        .iter()
        .map(|recipient| recipient.address.to_lowercase())
        .collect();
    addresses.sort_unstable();
    addresses.dedup();
    let key = moqui_lib::json::canonical_sha256(&serde_json::json!([identity, sender, addresses]));
    NewItem {
        kind: KIND_IN.to_string(),
        conversation_key: conversation.to_string(),
        idempotency_key: format!("mail:{key}"),
        payload: Some(payload.to_string()),
        content: Some(raw),
        content_location: None,
    }
}

/// `deliver#EdgeMail`, on the local node: a message its edge node took, delivered to the accounts its recipient
/// addresses resolve to here, as the SMTP listener delivers. An address no account takes now is logged and left (the
/// edge node accepted it while the account was there). A store that failed answers `retryLater`, so the queue tries it
/// again, not counted; the accounts that stored it have its Message-ID and do not store it twice. A message that is not
/// mail is an error, counted.
#[cfg(feature = "imap")]
pub(super) fn deliver_edge_mail(
    parameters: &BTreeMap<String, Value>,
    facade: &EntityFacade,
) -> Result<BTreeMap<String, Value>, LibError> {
    use super::delivery::{deliver, find_recipient, listener_options, Envelope, RecipientDsn, Recipients};
    let factory = current_factory()?;
    if on_edge_node(&factory) {
        return Err(LibError::new(
            "deliver#EdgeMail runs on a local node, not on an edge node",
        ));
    }
    let item = param_text(parameters, "queueItemId");
    let payload = payload(parameters)?;
    let raw = content(parameters)?;
    let envelope = Envelope {
        mail_from: json_text(&payload, "mailFrom"),
        helo: json_text(&payload, "helo"),
        client_ip: json_text(&payload, "clientIp"),
        protocol: json_text(&payload, "protocol"),
        session_id: json_text(&payload, "sessionId"),
        hostname: json_text(&payload, "hostname"),
        dsn_ret: json_text(&payload, "dsnRet"),
        dsn_envid: json_text(&payload, "dsnEnvid"),
    };
    let (mut options, delimiters) = listener_options(&factory);
    // what the edge node's listener trusted, it wrote itself or checked: its authserv-id and spam fields
    let edge_authserv = json_text(&payload, "authservId");
    if !edge_authserv.trim().is_empty() {
        options.authserv_id = edge_authserv;
    }
    for name in payload["spamHeaders"].as_array().map(Vec::as_slice).unwrap_or_default() {
        if let Some(name) = name
            .as_str()
            .filter(|name| !options.spam_headers.iter().any(|seen| seen.eq_ignore_ascii_case(name)))
        {
            options.spam_headers.push(name.to_string());
        }
    }
    // the delivery reads and writes the accounts as the listener does, with authorization off: _EDGE_ was authorized
    // for this service, and the addresses are resolved here
    let _authz = ExecutionContext::with_current(ExecutionContext::disable_authz);
    let mut recipients: Vec<Recipients> = Vec::new();
    for entry in payload["recipients"].as_array().map(Vec::as_slice).unwrap_or_default() {
        let dsn = RecipientDsn {
            address: json_text(entry, "address"),
            notify: json_text(entry, "notify"),
            original: json_text(entry, "original"),
        };
        let account = match find_recipient(facade, &dsn.address, &delimiters) {
            Ok(account) => account,
            Err(err) => {
                return Ok(retry_later(format!(
                    "Edge mail item {item}: the accounts were not read: {err}"
                )))
            }
        };
        let Some(account) = account else {
            tracing::warn!(
                "Edge mail item {item}: no account here takes {}, which the edge node accepted; it is left out",
                dsn.address
            );
            continue;
        };
        let group = match recipients.iter().position(|group| group.email_account_id == account) {
            Some(at) => &mut recipients[at],
            None => {
                recipients.push(Recipients {
                    email_account_id: account,
                    ..Recipients::default()
                });
                let last = recipients.len() - 1;
                &mut recipients[last]
            }
        };
        if !group.addresses.contains(&dsn.address) {
            group.addresses.push(dsn.address.clone());
        }
        if !(dsn.notify.is_empty() && dsn.original.is_empty())
            && !group.dsn.iter().any(|seen| seen.address == dsn.address)
        {
            group.dsn.push(dsn);
        }
    }
    if recipients.is_empty() {
        return Ok(BTreeMap::new());
    }
    let report = match deliver(facade, &raw, &envelope, &recipients, &options) {
        Ok(report) => report,
        // not mail: an error, counted, so it fails for good and is kept for inspection
        Err(text) => {
            tracing::error!("Edge mail item {item} is not mail: {text}");
            return Err(LibError::new(format!("edge mail item {item} is not mail: {text}")));
        }
    };
    if report.store_failed() {
        let failed: Vec<String> = report
            .deliveries
            .iter()
            .filter_map(|delivery| match &delivery.result {
                Err(text) => Some(format!("account {}: {text}", delivery.email_account_id)),
                Ok(_) => None,
            })
            .collect();
        // a store fails for this node's own reasons (its database, its files): not the item's, so not counted
        return Ok(retry_later(format!(
            "Edge mail item {item} was not stored for every account: {}",
            failed.join("; ")
        )));
    }
    tracing::info!(
        "Edge mail item {item} delivered to {} account(s) from <{}>",
        report.deliveries.len(),
        envelope.mail_from
    );
    Ok(BTreeMap::new())
}

// ---- out: the local node's sends through the edge node ----

/// Queue a message built whole (`raw`) for the edge node to relay, from `from` (the null reverse path when empty) to
/// `to`; the edge node's answer comes back as a `mailStatus` for `email_message_id` (none for a message with no row).
/// The item is in the caller's transaction when there is one.
pub(super) fn enqueue_outbound(
    facade: &EntityFacade,
    email_message_id: &str,
    message_id: &str,
    from: &str,
    to: &[String],
    raw: Vec<u8>,
) -> Result<(), Error> {
    if to.is_empty() {
        return Err(Error::new("a message for the edge node needs a recipient"));
    }
    let factory = current_factory().map_err(Error::from)?;
    // after unpairing nothing queues for whichever edge node comes next: the send fails, retryable, and the message
    // stays in the Outbox (plans/archive/Edge-Node.md §5.7)
    if !moqui_core::edge::settings(&factory).edge_node() && !moqui_core::edge::setup::is_paired(facade) {
        return Err(Error::new(
            "this node is not paired with an edge node, so mail for its edge: server is not queued",
        ));
    }
    let payload = serde_json::json!({
        "emailMessageId": email_message_id,
        "messageId": message_id,
        "from": from,
        "to": to,
    });
    let key = match (email_message_id, message_id) {
        ("", "") => {
            // a notice built whole with no row and no Message-ID of its own (a delivered DSN): its own hash
            use sha2::Digest as _;
            moqui_lib::codec::hex_encode(&sha2::Sha256::digest(&raw))
        }
        ("", message_id) => message_id.to_string(),
        (email_message_id, _) => email_message_id.to_string(),
    };
    let item = NewItem {
        kind: KIND_OUT.to_string(),
        // one key per message, so a message the relay keeps refusing holds no other
        conversation_key: format!("mailOut:{key}"),
        idempotency_key: String::new(),
        payload: Some(payload.to_string()),
        content: Some(raw),
        content_location: None,
    };
    let queued = queue::enqueue(&factory, facade, None, &item).map_err(Error::from)?;
    tracing::info!(
        "Email message {email_message_id} ({message_id}) queued for the edge node as item {}",
        queued.queue_item_id
    );
    Ok(())
}

/// What the relay answered.
enum Relayed {
    Accepted(String),
    /// Refused for good: a 5xx, or an address or envelope the relay could never take.
    Refused(String),
    /// Not now: the relay not reached, a 4xx, a lost connection.
    NotNow(String),
}

/// The MTA beside the edge node: `mail-delivery@relay-host` (default 127.0.0.1) and `mail-delivery@relay-port` (default 10025).
fn relay_address() -> (String, u16) {
    let host = moqui_core::context::conf_env::setting("mail-delivery@relay-host");
    let host = match host.trim() {
        "" => "127.0.0.1".to_string(),
        host => host.to_string(),
    };
    let port = moqui_core::context::conf_env::setting("mail-delivery@relay-port")
        .trim()
        .parse()
        .unwrap_or(10025);
    (host, port)
}

/// Relay `raw` to the MTA beside the edge node from envelope sender `from` (the null reverse path when empty).
fn relay(from: &str, to: &[String], raw: &[u8]) -> Relayed {
    let (host, port) = relay_address();
    if let Err(err) = moqui_core::entity::fence::check_effect(moqui_core::entity::fence::Effect::Mail, &host) {
        return Relayed::NotNow(err.to_string());
    }
    let sender = match from.trim() {
        "" => None,
        from => match from.parse::<lettre::Address>() {
            Ok(address) => Some(address),
            Err(err) => return Relayed::Refused(format!("{from} is not an address: {err}")),
        },
    };
    let mut recipients = Vec::with_capacity(to.len());
    for address in to {
        match address.parse::<lettre::Address>() {
            Ok(address) => recipients.push(address),
            Err(err) => return Relayed::Refused(format!("{address} is not an address: {err}")),
        }
    }
    let envelope = match lettre::address::Envelope::new(sender, recipients) {
        Ok(envelope) => envelope,
        Err(err) => return Relayed::Refused(err.to_string()),
    };
    // through a relay that ends the session at its deadline and bounds what the MTA sends (SEC-MAIL-83)
    let addresses: Vec<std::net::SocketAddr> = match std::net::ToSocketAddrs::to_socket_addrs(&(host.as_str(), port)) {
        Ok(found) => found.collect(),
        Err(err) => return Relayed::NotNow(format!("the relay {host}:{port}: {err}")),
    };
    let relay = match super::relay::Relay::start(
        &addresses,
        RELAY_TIMEOUT,
        std::time::Instant::now() + RELAY_SESSION,
        super::relay::MAX_REPLIES,
        &format!("relay {host}:{port}"),
    ) {
        Ok(relay) => relay,
        Err(err) => return Relayed::NotNow(format!("the relay {host}:{port}: {err}")),
    };
    let transport = lettre::SmtpTransport::builder_dangerous(relay.local.ip().to_string())
        .port(relay.local.port())
        .timeout(Some(RELAY_TIMEOUT))
        .build();
    let sent = lettre::Transport::send_raw(&transport, &envelope, raw);
    drop(relay);
    match sent {
        Ok(response) => Relayed::Accepted(format!(
            "{} {}",
            response.code(),
            response.message().collect::<Vec<_>>().join(" ")
        )),
        Err(err) if err.is_permanent() => Relayed::Refused(err.to_string()),
        Err(err) => Relayed::NotNow(format!("the relay {host}:{port}: {err}")),
    }
}

/// The idempotency key of the relay's answer to `mailOut` item `item`.
fn status_key(item: &str) -> String {
    format!("status:{item}")
}

/// Whether the relay's answer to `mailOut` item `item` of `node` is queued already: it was relayed, and an apply that
/// ran again after a rollback must not relay it twice.
fn relayed_before(facade: &EntityFacade, node: &str, item: &str) -> Result<bool, LibError> {
    let found = facade
        .find(queue::QUEUE_ITEM)?
        .eq("pairedNodeId", Value::string(node))
        .eq("directionEnumId", Value::string(queue::TO_LOCAL))
        .eq("idempotencyKey", Value::string(status_key(item)))
        .select_field("queueItemId")
        .disable_authz()
        .one()?;
    Ok(found.is_some())
}

/// `deliver#EdgeOutboundMail`, on the edge node: a message its local node sent, relayed to the MTA beside it, from the
/// VERP sender when `mail-delivery@bounce-domain` is set. The answer is queued back (`mailStatus`) in a transaction of its
/// own right after the relay, and an apply that finds it queued does not relay again. A relay that cannot take it now
/// answers `retryLater`, so the item waits, not counted.
pub(super) fn deliver_edge_outbound_mail(
    parameters: &BTreeMap<String, Value>,
    facade: &EntityFacade,
) -> Result<BTreeMap<String, Value>, LibError> {
    let factory = current_factory()?;
    if !on_edge_node(&factory) {
        return Err(LibError::new(
            "deliver#EdgeOutboundMail runs on an edge node, not on a local node",
        ));
    }
    let item = param_text(parameters, "queueItemId");
    let node = param_text(parameters, "pairedNodeId");
    if relayed_before(facade, &node, &item)? {
        tracing::info!("Edge outbound mail item {item} was relayed before; not again");
        return Ok(BTreeMap::new());
    }
    let payload = payload(parameters)?;
    let raw = content(parameters)?;
    let to: Vec<String> = payload["to"]
        .as_array()
        .map(|list| {
            list.iter()
                .filter_map(|entry| entry.as_str().map(str::to_string))
                .collect()
        })
        .unwrap_or_default();
    let from = json_text(&payload, "from");
    #[cfg(feature = "imap")]
    let original_from = from.clone();
    let domain = bounce_domain();
    // the null reverse path (a notice) stays null; any other gets the VERP sender, so a bounce names this item: one for
    // the relay, one per recipient domain for the MTA in moqui (SEC-MAIL-91). Without the tag's key, the sender's own.
    let verp = |scope: &str| -> Option<String> {
        if from.trim().is_empty() || domain.is_empty() {
            return None;
        }
        bounce_address(&item, scope, &domain)
            .inspect_err(|err| tracing::warn!("Edge outbound mail item {item} goes without a VERP sender: {err}"))
            .ok()
    };
    // a paired node never sends as the server's or another pairing's addresses or domains, whichever MTA sends it: the
    // MTA beside the node may sign for any domain it is set up for (SEC-MAIL-90)
    #[cfg(feature = "imap")]
    let paired = super::auth::paired_domains(facade, &node)?;
    #[cfg(feature = "imap")]
    if let Some(why) = refused_sender(&factory, facade, &original_from, &raw, &paired)? {
        tracing::warn!("Edge outbound mail item {item} of paired node {node} refused: {why}");
        refuse(&factory, facade, &node, &item, &why)?;
        return Ok(BTreeMap::new());
    }
    #[cfg(feature = "imap")]
    if super::mx::mta() == super::mx::Mta::Moqui {
        // the MTA in moqui (E5b): signed here, recorded per recipient domain in this item's transaction, delivered to
        // the MX by the delivery thread; the answers come back as mailStatus from there
        let all_in_one = moqui_core::edge::settings(&factory).all_in_one();
        // internal mail: from the paired node's own domain (on a dedicated edge node, whatever it sent)
        let internal = !all_in_one || super::auth::from_domain(&raw).is_some_and(|domain| paired.contains(&domain));
        let signed = if internal {
            super::auth::sign_for_paired(raw, &paired)
        } else {
            raw
        };
        // the local node's own accounts are queued back to it, not sent round through this node's port 25; on an
        // all-in-one node the server's own accounts are delivered here
        let split = split_local(facade, &factory, &node, &to)?;
        if !split.back.is_empty() {
            queue_back(
                &factory,
                facade,
                &node,
                &item,
                &original_from,
                &split.back,
                &signed,
                internal,
            )?;
        }
        let own = if split.own.is_empty() {
            OwnResults::default()
        } else {
            deliver_own(&factory, facade, &item, &original_from, &split.own, &signed, internal)
        };
        let local: Vec<String> = split.back.iter().chain(&own.stored).cloned().collect();
        let rows = super::mx::record(
            &factory,
            facade,
            &node,
            &item,
            &|scope: &str| verp(scope).unwrap_or_else(|| from.clone()),
            &split.external,
            &local,
            &own.refused,
            &signed,
        )?;
        tracing::info!(
            "Edge outbound mail item {item}: {} queued back to the local node, {} delivered to this server's own \
             accounts, {} refused by them, {rows} domain(s) to deliver to by MX",
            split.back.len(),
            own.stored.len(),
            own.refused.len()
        );
        return Ok(BTreeMap::new());
    }
    let sender = verp("").unwrap_or_else(|| from.clone());
    let (status, reply) = match relay(&sender, &to, &raw) {
        Relayed::Accepted(reply) => ("accepted", reply),
        Relayed::Refused(reply) => ("bounced", reply),
        Relayed::NotNow(reason) => return Ok(retry_later(format!("Edge outbound mail item {item}: {reason}"))),
    };
    tracing::info!("Edge outbound mail item {item} to {}: {status}, {reply}", to.join(", "));
    let back = NewItem {
        kind: KIND_STATUS.to_string(),
        conversation_key: format!("mailStatus:{item}"),
        // one answer per item, which also marks it relayed (relayed_before)
        idempotency_key: status_key(&item),
        payload: Some(serde_json::json!({"queueItemId": item, "status": status, "reply": reply}).to_string()),
        content: None,
        content_location: None,
    };
    // its own transaction, committed now: the relay took it, so whatever happens to this apply it is not relayed again
    #[cfg(feature = "imap")]
    let paired_node = node.clone();
    let node = Some(node.as_str()).filter(|node| !node.is_empty());
    let queued = facade.transactions_for(queue::QUEUE_ITEM).and_then(|tx| {
        tx.run(moqui_core::transaction::TransactionAttribute::ForceNew, None, || {
            // the recipients a later report to the VERP address may name (SEC-MAIL-91)
            #[cfg(feature = "imap")]
            if status == "accepted" && sender != from {
                super::mx::record_relayed(facade, &paired_node, &item, &sender, &to)?;
            }
            queue::enqueue(&factory, facade, node, &back)
        })
    });
    if let Err(err) = queued {
        tracing::error!("Edge outbound mail item {item} was relayed ({status}), but its answer was not queued: {err}");
    }
    Ok(BTreeMap::new())
}

/// Where the recipients of a paired node's `mailOut` item go.
#[cfg(feature = "imap")]
#[derive(Debug, Default, PartialEq, Eq)]
struct Split {
    /// The paired node's own accounts (its replicated `mailRecipients`): queued back to it.
    back: Vec<String>,
    /// On an all-in-one node, the server's own accounts, each with its account: delivered here.
    own: Vec<(String, String)>,
    /// The rest: delivered to their MX.
    external: Vec<String>,
}

/// Split `to` by where each recipient goes: back to the paired node when `paired` has it, else to the server's own
/// account `own` finds, else by MX. An address both sides have (ownership is exclusive, plans/archive/Edge-Node.md §10) goes
/// back to the paired node, as the sender's own side, logged as an error naming it.
#[cfg(feature = "imap")]
fn split_recipients(
    to: &[String],
    paired: impl Fn(&str) -> bool,
    mut own: impl FnMut(&str) -> Result<Option<String>, LibError>,
) -> Result<Split, LibError> {
    let mut split = Split::default();
    for address in to {
        let account = own(address)?;
        if paired(address) {
            if let Some(account) = account {
                tracing::error!(
                    "Edge outbound mail to {address}: the server's account {account} and the paired node both have \
                     it; an address belongs to one side, queued back to the paired node"
                );
            }
            split.back.push(address.clone());
        } else if let Some(account) = account {
            split.own.push((address.clone(), account));
        } else {
            split.external.push(address.clone());
        }
    }
    Ok(split)
}

/// The recipients of `to` by where they go ([`Split`]): local node `node`'s own accounts, from its replicated
/// `mailRecipients`; on an all-in-one node the server's own hosted and shared accounts; and the rest.
#[cfg(feature = "imap")]
fn split_local(
    facade: &EntityFacade,
    factory: &ExecutionContextFactory,
    node: &str,
    to: &[String],
) -> Result<Split, LibError> {
    let values = moqui_core::edge::replica::list_values(facade, Some(node), RECIPIENT_SET, None, 1_000_000)?;
    let maps = super::delivery::recipient_maps(&values);
    let (_, delimiters) = super::delivery::listener_options(factory);
    let all_in_one = moqui_core::edge::settings(factory).all_in_one();
    split_recipients(
        to,
        |address| {
            maps.iter()
                .any(|(of, map)| of == node && map.find(address, &delimiters).is_some())
        },
        |address| {
            if all_in_one {
                super::delivery::find_recipient(facade, address, &delimiters)
            } else {
                Ok(None)
            }
        },
    )
}

/// Why a paired node's `mailOut` item may not go out from this edge or all-in-one node, or none: its envelope sender or
/// `From` is an address the server holds (`own_claim` names its holder), or of a domain that the paired node does not
/// have and the server or another pairing does (`own_domains` not in `paired`), or the server's bounce domain, which it
/// holds whole. Ownership is exclusive (plans/archive/Edge-Node.md §10): a paired node never sends as the server's users
/// or another pairing's, so it never gets their signature.
#[cfg(feature = "imap")]
fn sender_refusal(
    senders: &[String],
    paired: &std::collections::BTreeSet<String>,
    own_domains: &std::collections::BTreeSet<String>,
    bounce_domain: &str,
    mut own_claim: impl FnMut(&str) -> Result<Option<String>, LibError>,
) -> Result<Option<String>, LibError> {
    for address in senders {
        let Some((_, domain)) = address.trim().rsplit_once('@') else {
            continue;
        };
        let domain = domain.trim().trim_end_matches('.').to_ascii_lowercase();
        if let Some(holder) = own_claim(address.trim())? {
            return Ok(Some(moqui_core::edge::claims::claimed_message(
                moqui_core::edge::claims::ClaimKind::MailAddress,
                address.trim(),
                &holder,
            )));
        }
        let bounce = !bounce_domain.is_empty() && domain.eq_ignore_ascii_case(bounce_domain.trim_end_matches('.'));
        if bounce || (own_domains.contains(&domain) && !paired.contains(&domain)) {
            return Ok(Some(format!(
                "the sender {address} is of mail domain {domain}, which is not the paired node's but the server's or \
                 another paired node's"
            )));
        }
    }
    Ok(None)
}

/// Why the sender rule, the signature and the mailbox could read different senders in `raw`'s `From` (SEC-MAIL-89):
/// more than one `From` field, other than one mailbox in it as the store reads it (`mail-parser`), or that mailbox
/// not the address [`super::auth::from_address`] reads; none when they agree or the message has no `From`.
#[cfg(feature = "imap")]
fn ambiguous_from(raw: &[u8]) -> Option<String> {
    let (head, _) = super::delivery::split_head(raw);
    let fields = super::delivery::header_fields(head)
        .into_iter()
        .map(super::delivery::field_name_value)
        .filter(|(name, _)| name.eq_ignore_ascii_case("From"))
        .count();
    match fields {
        0 => return None,
        1 => {}
        count => return Some(format!("the message has {count} From fields")),
    }
    let parsed = mail_parser::MessageParser::default().parse(raw);
    let mailboxes: Vec<String> = parsed
        .as_ref()
        .and_then(|message| message.from())
        .map(|list| {
            list.mailboxes()
                .map(|mailbox| mailbox.address().unwrap_or_default().trim().to_string())
                .collect()
        })
        .unwrap_or_default();
    let [stored] = mailboxes.as_slice() else {
        return Some(format!("its From field has {} mailboxes, not one", mailboxes.len()));
    };
    let read = super::auth::from_address(raw).unwrap_or_default();
    (!stored.eq_ignore_ascii_case(&read))
        .then(|| format!("its From field reads as {stored} to the mailbox but as {read} to the sender rule"))
}

/// [`sender_refusal`] of `from` (the envelope sender) and the `From` field of `raw`, on this server; first a `From`
/// read two ways ([`ambiguous_from`]).
#[cfg(feature = "imap")]
fn refused_sender(
    factory: &ExecutionContextFactory,
    facade: &EntityFacade,
    from: &str,
    raw: &[u8],
    paired: &std::collections::BTreeSet<String>,
) -> Result<Option<String>, LibError> {
    if let Some(why) = ambiguous_from(raw) {
        return Ok(Some(why));
    }
    let mut senders: Vec<String> = Vec::new();
    for address in [Some(from.trim().to_string()), super::auth::from_address(raw)]
        .into_iter()
        .flatten()
    {
        if !address.is_empty() && !senders.iter().any(|seen| seen.eq_ignore_ascii_case(&address)) {
            senders.push(address);
        }
    }
    // the server's own accounts' domains (on an all-in-one node) and every pairing's (SEC-MAIL-90); the paired
    // node's own are taken out by `sender_refusal`
    let own_domains = super::auth::kept_hosted_domains(facade, moqui_core::edge::settings(factory).role)?;
    sender_refusal(&senders, paired, &own_domains, &bounce_domain(), |address| {
        moqui_core::edge::claims::own_claim(
            factory,
            facade,
            moqui_core::edge::claims::ClaimKind::MailAddress,
            address,
        )
    })
}

/// Answer paired node `node`'s `mailOut` item `item` refused for good (`bounced`, `why`), in the item's transaction: one
/// answer per item, which also marks it done ([`relayed_before`]).
#[cfg(feature = "imap")]
fn refuse(
    factory: &ExecutionContextFactory,
    facade: &EntityFacade,
    node: &str,
    item: &str,
    why: &str,
) -> Result<(), LibError> {
    let back = NewItem {
        kind: KIND_STATUS.to_string(),
        conversation_key: format!("mailStatus:{item}"),
        idempotency_key: status_key(item),
        payload: Some(
            serde_json::json!({"queueItemId": item, "status": "bounced", "reply": format!("Refused: {why}")})
                .to_string(),
        ),
        content: None,
        content_location: None,
    };
    queue::enqueue(factory, facade, Some(node).filter(|node| !node.is_empty()), &back)?;
    Ok(())
}

/// What the server's own accounts did with a paired node's message: the recipients stored, and those refused, each
/// `address: why`, for the item's status.
#[cfg(feature = "imap")]
#[derive(Debug, Default, PartialEq, Eq)]
struct OwnResults {
    stored: Vec<String>,
    refused: Vec<String>,
}

/// The [`OwnResults`] of a delivery to `own` (address, account): each account's result in `report`, or the delivery's
/// refusal (`Err`, not mail) for all. An account gone since, or one whose store failed, refuses its recipients; one
/// with no result is refused as not tried.
#[cfg(feature = "imap")]
fn own_results(item: &str, own: &[(String, String)], report: Result<&[super::delivery::Delivery], &str>) -> OwnResults {
    use super::delivery::Outcome;
    let mut results = OwnResults::default();
    for (address, account) in own {
        let result = match report {
            Err(why) => Err(format!("not delivered to the server's account {account}: {why}")),
            Ok(deliveries) => match deliveries.iter().find(|delivery| delivery.email_account_id == *account) {
                Some(delivery) => match &delivery.result {
                    Ok(Outcome::Stored { .. } | Outcome::Duplicate) => Ok(()),
                    Ok(Outcome::Gone) => Err(format!("the server's account {account} is gone")),
                    Err(err) => Err(format!("not stored in the server's account {account}: {err}")),
                },
                None => Err(format!("the server's account {account} was not tried")),
            },
        };
        match result {
            Ok(()) => results.stored.push(address.clone()),
            Err(why) => {
                tracing::error!("Edge outbound mail item {item} to {address}: {why}");
                results.refused.push(format!("{address}: {why}"));
            }
        }
    }
    results
}

/// Deliver `signed` to the server's own accounts of `own` (address, account) on an all-in-one node: mail from its
/// paired node to the server's users, as the listener delivers it. Any field claiming the listener's authserv-id (else
/// this node's host name) is dropped (forged), and when `internal` (from the paired node's own domain) the
/// `Authentication-Results` of this node's own key is put on top. Each account's store is in a transaction of its
/// own, so an apply run again finds it stored (`Outcome::Duplicate`). Never fails: an account that does not take it
/// refuses its recipients, logged, and the rest are delivered (the failure tolerance of AGENTS.md).
#[cfg(feature = "imap")]
fn deliver_own(
    factory: &ExecutionContextFactory,
    facade: &EntityFacade,
    item: &str,
    from: &str,
    own: &[(String, String)],
    signed: &[u8],
    internal: bool,
) -> OwnResults {
    use super::delivery::{Envelope, Recipients};
    let hostname = super::mx::hostname();
    let (mut options, _) = super::delivery::listener_options(factory);
    if options.authserv_id.is_empty() {
        options.authserv_id = hostname.clone();
    }
    let fields: Vec<String> = if internal {
        super::auth::verify_internal(signed, &options.authserv_id)
            .into_iter()
            .collect()
    } else {
        Vec::new()
    };
    let raw = super::auth::rewrite_head(signed, &options.authserv_id, &options.spam_headers, &fields);
    let envelope = Envelope {
        mail_from: from.to_string(),
        helo: hostname.clone(),
        client_ip: "127.0.0.1".to_string(),
        protocol: "ESMTP".to_string(),
        session_id: item.to_string(),
        hostname,
        ..Envelope::default()
    };
    let mut groups: Vec<Recipients> = Vec::new();
    for (address, account) in own {
        match groups.iter_mut().find(|group| group.email_account_id == *account) {
            Some(group) => group.addresses.push(address.clone()),
            None => groups.push(Recipients {
                email_account_id: account.clone(),
                addresses: vec![address.clone()],
                ..Recipients::default()
            }),
        }
    }
    let report = super::delivery::deliver(facade, &raw, &envelope, &groups, &options);
    own_results(
        item,
        own,
        report
            .as_ref()
            .map(|report| report.deliveries.as_slice())
            .map_err(String::as_str),
    )
}

/// What [`queue_back`] queues of `signed`: without an `Authentication-Results` that claims `hostname`, which the local
/// node trusts as this node's (SEC-MAIL-95; [`deliver_own`] drops it too), with this node's own on top when `internal`.
#[cfg(feature = "imap")]
fn queued_back_message(signed: &[u8], hostname: &str, internal: bool) -> Vec<u8> {
    let fields: Vec<String> = internal
        .then(|| super::auth::verify_internal(signed, hostname))
        .flatten()
        .into_iter()
        .collect();
    super::auth::rewrite_head(signed, hostname, &[], &fields)
}

/// Queue `signed` back to local node `node` as mail for its own accounts `local` (internal mail through the edge node),
/// in the item's transaction, with the `Authentication-Results` of this node's own key on it when `internal` (from the
/// node's own domain).
#[cfg(feature = "imap")]
#[allow(clippy::too_many_arguments)]
fn queue_back(
    factory: &ExecutionContextFactory,
    facade: &EntityFacade,
    node: &str,
    item: &str,
    from: &str,
    local: &[String],
    signed: &[u8],
    internal: bool,
) -> Result<(), LibError> {
    use super::delivery::{Envelope, Options, RecipientDsn};
    let hostname = super::mx::hostname();
    let raw = queued_back_message(signed, &hostname, internal);
    let envelope = Envelope {
        mail_from: from.to_string(),
        helo: hostname.clone(),
        client_ip: "127.0.0.1".to_string(),
        protocol: "ESMTP".to_string(),
        session_id: item.to_string(),
        hostname: hostname.clone(),
        ..Envelope::default()
    };
    let recipients: Vec<RecipientDsn> = local
        .iter()
        .map(|address| RecipientDsn {
            address: address.clone(),
            ..RecipientDsn::default()
        })
        .collect();
    let trusted = Options {
        spam_headers: Vec::new(),
        authserv_id: hostname,
    };
    let back = inbound_item_trusting(raw, &envelope, &recipients, &format!("mail:{item}"), &trusted);
    queue::enqueue(factory, facade, Some(node), &back)?;
    Ok(())
}

/// The local node's `mailOut` item `item`: the message it carried, `(emailMessageId, messageId)`.
fn outbound_message(facade: &EntityFacade, item: &str) -> Result<Option<(String, String)>, LibError> {
    let Some(row) = facade
        .find(queue::QUEUE_ITEM)?
        .eq("queueItemId", Value::string(item))
        .eq("directionEnumId", Value::string(queue::TO_EDGE))
        .eq("kind", Value::string(KIND_OUT))
        .select_field("payload")
        .disable_authz()
        .one()?
    else {
        return Ok(None);
    };
    let payload: serde_json::Value = serde_json::from_str(&field_text(&row, "payload")).unwrap_or_default();
    Ok(Some((
        json_text(&payload, "emailMessageId"),
        json_text(&payload, "messageId"),
    )))
}

/// Put message `email_message_id` back where a failed send leaves it, with `error`: a mail client's message in its
/// account's Outbox (`ES_READY` with `sendError`, no folder), another `ES_BOUNCED` with `sendError`; with
/// `bounced_late` (a later report that every recipient failed), any message `ES_BOUNCED` where it is. Only while it is
/// still as the send left it (Sent, with Message-ID `message_id`), so a message sent again or cancelled since is left.
fn back_to_outbox(
    facade: &EntityFacade,
    email_message_id: &str,
    message_id: &str,
    error: &str,
    bounced_late: bool,
) -> Result<(), LibError> {
    let _authz = ExecutionContext::with_current(ExecutionContext::disable_authz);
    let Some(message) = find_one(facade, MESSAGE, "emailMessageId", email_message_id)? else {
        tracing::warn!(
            "Email message {email_message_id} did not go out through the edge node, but it is gone: {error}"
        );
        return Ok(());
    };
    if field_text(&message, "statusId") != "ES_SENT" || field_text(&message, "messageId") != message_id {
        tracing::warn!(
            "Email message {email_message_id} ({message_id}) did not go out through the edge node, but it is {} {} now; \
             left as it is: {error}",
            field_text(&message, "statusId"),
            field_text(&message, "messageId")
        );
        return Ok(());
    }
    let client = !field_text(&message, "emailAccountId").is_empty();
    let mut row = facade.make_value(MESSAGE)?;
    row.set("emailMessageId", Value::string(email_message_id));
    row.set("sendError", Value::string(error.chars().take(4000).collect::<String>()));
    if client && !bounced_late {
        // the Outbox: ready with an error and no folder (EmailClientServices record#SendResult)
        row.set("statusId", Value::string("ES_READY"));
        row.set("emailFolderId", Value::Null);
        row.set("sendClaimDate", Value::Null);
    } else {
        row.set("statusId", Value::string("ES_BOUNCED"));
    }
    row.update(facade)?;
    tracing::warn!("Email message {email_message_id} ({message_id}) did not go out through the edge node: {error}");
    Ok(())
}

/// Some recipients of message `email_message_id` did not get it and others did: it stays Sent (a resend would reach
/// those that got it again), with `sendError` naming the refused, only while it is still as the send left it.
fn note_refused(
    facade: &EntityFacade,
    email_message_id: &str,
    message_id: &str,
    refused: &str,
) -> Result<(), LibError> {
    let _authz = ExecutionContext::with_current(ExecutionContext::disable_authz);
    let Some(message) = find_one(facade, MESSAGE, "emailMessageId", email_message_id)? else {
        return Ok(());
    };
    if field_text(&message, "statusId") != "ES_SENT" || field_text(&message, "messageId") != message_id {
        tracing::warn!("Email message {email_message_id} ({message_id}) was not delivered to all; it is not as sent now: {refused}");
        return Ok(());
    }
    let mut row = facade.make_value(MESSAGE)?;
    row.set("emailMessageId", Value::string(email_message_id));
    row.set(
        "sendError",
        Value::string(
            format!("Not delivered to: {refused}")
                .chars()
                .take(4000)
                .collect::<String>(),
        ),
    );
    row.update(facade)?;
    tracing::warn!("Email message {email_message_id} ({message_id}) was sent, but not delivered to: {refused}");
    Ok(())
}

/// `note#EdgeMailStatus`, on the local node: the edge node's answer for one of this node's `mailOut` items, found by
/// its id in this node's own outbox (what the edge node names is never trusted for the message). A refusal (bounced,
/// from the relay or a later notification, or no recipient reached) puts the message back ([`back_to_outbox`]); a
/// partial delivery (some recipients refused, others reached) leaves it Sent with the refused named in its send error;
/// accepted and delayed are logged.
pub(super) fn note_edge_mail_status(
    parameters: &BTreeMap<String, Value>,
    facade: &EntityFacade,
) -> Result<BTreeMap<String, Value>, LibError> {
    if on_edge_node(&*current_factory()?) {
        return Err(LibError::new(
            "note#EdgeMailStatus runs on a local node, not on an edge node",
        ));
    }
    let payload = payload(parameters)?;
    let item = json_text(&payload, "queueItemId");
    let status = json_text(&payload, "status");
    let reply = json_text(&payload, "reply");
    let Some((email_message_id, message_id)) = outbound_message(facade, &item)? else {
        tracing::warn!(
            "The edge node answered {status} for mail item {item}, which is not in this node's outbox: {reply}"
        );
        return Ok(BTreeMap::new());
    };
    if status == "partial" && !email_message_id.is_empty() {
        note_refused(facade, &email_message_id, &message_id, &reply)?;
        return Ok(BTreeMap::new());
    }
    if status != "bounced" || email_message_id.is_empty() {
        tracing::info!(
            "Email message {email_message_id} ({message_id}), item {item}: the edge node says {status}: {reply}"
        );
        return Ok(BTreeMap::new());
    }
    // a later report that every recipient failed (SEC-MAIL-91): bounced where it is, not back in the Outbox
    let late = payload["late"].as_bool().unwrap_or(false);
    back_to_outbox(
        facade,
        &email_message_id,
        &message_id,
        &format!("Bounced: {reply}"),
        late,
    )?;
    Ok(BTreeMap::new())
}

/// `fail#EdgeOutboundMail`, on the local node, the failed-service of kind `mailOut`: an item that failed for good
/// (unpairing, the retention period, the size cap) puts its message back ([`back_to_outbox`]), so the failure is not
/// silent.
pub(super) fn fail_edge_outbound_mail(
    parameters: &BTreeMap<String, Value>,
    facade: &EntityFacade,
) -> Result<BTreeMap<String, Value>, LibError> {
    let payload = payload(parameters)?;
    let email_message_id = json_text(&payload, "emailMessageId");
    if email_message_id.is_empty() {
        tracing::error!(
            "Mail item {} for the edge node failed for good: {}",
            param_text(parameters, "queueItemId"),
            param_text(parameters, "error")
        );
        return Ok(BTreeMap::new());
    }
    back_to_outbox(
        facade,
        &email_message_id,
        &json_text(&payload, "messageId"),
        &format!("Not sent through the edge node: {}", param_text(parameters, "error")),
        false,
    )?;
    Ok(BTreeMap::new())
}

/// `fail#EdgeMail`, on the edge node, the failed-service of kind `mail`: mail its listener answered 250 for that never
/// reached the local node (unpairing, the retention period, the size cap) is logged as an error with its sender and
/// recipients, so whoever reads the log can tell them (SEC-MAIL-86).
pub(super) fn fail_edge_mail(
    parameters: &BTreeMap<String, Value>,
    _facade: &EntityFacade,
) -> Result<BTreeMap<String, Value>, LibError> {
    let payload = payload(parameters)?;
    tracing::error!(
        "{}",
        failed_mail_text(
            &param_text(parameters, "queueItemId"),
            &payload,
            &param_text(parameters, "error")
        )
    );
    Ok(BTreeMap::new())
}

/// The log line of a `mail` item that failed for good: its id, envelope sender, recipient addresses and why.
fn failed_mail_text(item: &str, payload: &serde_json::Value, why: &str) -> String {
    let recipients: Vec<&str> = payload["recipients"]
        .as_array()
        .map(|list| list.iter().filter_map(|entry| entry["address"].as_str()).collect())
        .unwrap_or_default();
    format!(
        "Mail item {item} taken for the local node failed for good and was not delivered: from <{}> to {}: {why}",
        json_text(payload, "mailFrom"),
        recipients.join(", ")
    )
}

#[cfg(all(test, feature = "imap"))]
#[path = "edge_mail_tests.rs"]
mod tests;
