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

//! Mail the SMTP listener received for the hosted and shared accounts (moqui-host's `inbound-smtp` feature, behind the
//! edge gateway; docs/interfaces/Mail-Inbound.md). The listener asks [`find_recipient`] at each `RCPT TO` and hands the message to
//! [`deliver`] after `DATA`; both run on a request worker with authorization disabled.
//!
//! Routing: a recipient is an account of kind EakHosted or EakShared that is not removed and has no incoming (IMAP or
//! POP) server, since an account the sync feeds would get every message twice. The address matches the account's
//! address, then one of its `EmailIdentity` addresses, without regard to case; then the same for the address without
//! its plus tag (`sales+news@` is `sales@`), the delimiters being the listener's `smtp-server` `plus-separator` characters. One
//! address is one account: when several accounts claim it at the same step, the one made first (the lowest sequenced
//! id) gets the mail and a warning names the others, so an identity added later cannot read another account's mail.
//! [`RecipientMap`] answers by the same rules from copies of the rows held in memory: an edge node's replicated set
//! `mailRecipients` (plans/archive/Edge-Node.md §5.4).
//!
//! Delivery, once per account however many of its addresses were recipients:
//!
//! 1. The trace fields go on top: `Return-Path` (the envelope sender; any the message had is removed), a
//!    `Delivered-To` per recipient address of the account, and `Received`. With `smtp-server@authserv-id` set only the
//!    `Authentication-Results` fields of the gateway (that authserv-id) are kept; the gateway's verdict is trusted and
//!    nothing is verified again.
//! 2. A message the account already received (the same Message-ID) is not stored again, so the gateway's retry after a
//!    451 does not double the accounts that took it the first time.
//! 3. The message is stored as the sync stores fetched mail ([`super::store::store_message`]: the `EmailMessage` in the
//!    Inbox, its files as DbResource, its thread), in a transaction of its own; the app's `EmailMessage` ECA files it
//!    on the records by the account's filing policy. Mail the gateway marked as spam (one of `smtp-server` `spam-headers` says
//!    yes) goes to the Junk folder instead and is not filed.
//! 4. For Inbox mail: the email ECAs, the account's rules (`run#EmailRules`), the snooze wake and the out-of-office
//!    reply; then the account's users' counts. Each of these logs its own failure and the message stays stored.
//!
//! A store that fails is that account's [`Delivery`] error, which the listener answers with 451 (in LMTP, for that
//! account's recipients only); the other accounts keep their copy.
//!
//! DSN (RFC 3461, with `smtp-server` `dsn`): a recipient the gateway passed an `ORCPT` for gets an `Original-Recipient`
//! trace field, and the recipients whose `NOTIFY` has `SUCCESS` and whose account stored the message get one "delivered"
//! `multipart/report` (RFC 3464) to the envelope sender, from the null reverse path, through the outgoing server of the
//! first such account. The notice goes only when the sender is authenticated ([`notice_authenticated`], SEC-MAIL-06):
//! `smtp-server@authserv-id` is set and the trusted results show `spf=pass`, or `dmarc=pass` with its `header.from` aligned
//! with the envelope sender's domain; otherwise it would be backscatter to an address anyone may write. A failure needs
//! no DSN from here: the listener refuses at the time and the gateway reports it.

use std::collections::{HashMap, HashSet};

use moqui_lib::error::Error as LibError;
use moqui_lib::object::Value;

use super::implementation::{find_one, force_cache, force_new};
use super::inbound::{run_stored_ecas, stamp_millis, StoredMessage};
use super::store::{self, header_value, parse_message, Placement, MESSAGE};
use super::sync::{
    account_info, account_users, after_new_mail, load_folders, property_number, publish_counts, run_rules,
    run_rules_in_frame, value_number, ACCOUNT,
};
use moqui_core::entity::{Condition, EntityFacade, EntityValue};
use moqui_core::service::util::{field_text, now_millis};

const IDENTITY: &str = "moqui.basic.email.EmailIdentity";
/// The sum of an account's `EmailMessage.messageSize`, held to its quota.
const ACCOUNT_BYTES: &str = "moqui.basic.email.EmailAccountBytes";
/// The bytes of mail an account keeps when its `quotaBytes` is empty and the conf's `email-client` `mailbox-quota`
/// names none: 10 GiB.
const DEFAULT_QUOTA: i64 = 10 * 1024 * 1024 * 1024;
/// The account kinds the listener delivers to.
const KINDS: [&str; 2] = ["EakHosted", "EakShared"];

/// The notification an account's users get when it fills up (SEC-MAIL-07).
pub const FULL_TOPIC: &str = "EmailMailboxFull";

/// Whether account `account_id` keeps its quota of mail or more (SEC-MAIL-07): the sum of its messages'
/// `messageSize` (which counts their attachments) against its `quotaBytes`, else the conf's `email-client`
/// `mailbox-quota` (10 GiB). The listener then answers its recipients 452 at `RCPT TO`, and [`deliver`] holds mail
/// an edge node queued for it (a temporary failure, tried again), so nothing is lost while its owner makes room.
///
/// Each check keeps `EmailAccountSync.quotaFullDate` (the account's sync row, D4): set when the account is found over, cleared when found under. The
/// field is replicated to an edge node (`mailRecipients`), whose listener answers 452 for it too, and the job
/// `check#FullMailboxes` checks the accounts it marks again, since a full account gets no mail that would. The first
/// time an account is found over, a warning names it and its users are told ([`FULL_TOPIC`]). False for an account
/// that is not there.
///
/// # Errors
///
/// Returns an error when the database cannot be read; the listener answers that with a temporary failure.
pub fn over_quota(facade: &EntityFacade, account_id: &str) -> Result<bool, LibError> {
    let Some(row) = find_one(facade, ACCOUNT, "emailAccountId", account_id)? else {
        return Ok(false);
    };
    over_quota_of(facade, &row)
}

/// [`over_quota`] of an account's row.
fn over_quota_of(facade: &EntityFacade, account: &EntityValue) -> Result<bool, LibError> {
    let account_id = field_text(account, "emailAccountId");
    let quota = value_number(account.get("quotaBytes"))
        .filter(|bytes| *bytes > 0)
        .unwrap_or_else(|| property_number("mailbox-quota", DEFAULT_QUOTA));
    let used = find_one(facade, ACCOUNT_BYTES, "emailAccountId", &account_id)?
        .and_then(|row| value_number(row.get("totalBytes")))
        .unwrap_or(0);
    let over = used >= quota;
    // the mark is the account's sync state (EmailAccountSync), not the account (D4)
    let marked = find_one(facade, super::sync::ACCOUNT_SYNC, "emailAccountId", &account_id)?
        .is_some_and(|sync| !field_text(&sync, "quotaFullDate").is_empty());
    if over == marked {
        return Ok(over);
    }
    let address = field_text(account, "emailAddress");
    match mark_full(facade, &account_id, over, || {
        notify_full(&account_id, &address, used, quota)
    }) {
        Ok(true) if over => {
            tracing::warn!(
                account = %account_id,
                "Email account {account_id} is over its mailbox quota ({used} of {quota} bytes): the SMTP listener \
                 and the edge node refuse its mail with 452 until it is under (quotaBytes, email-client mailbox-quota)"
            );
        }
        Ok(true) => {
            tracing::info!("Email account {account_id} is under its mailbox quota again ({used} of {quota} bytes)")
        }
        Ok(false) => {}
        Err(err) => tracing::error!(
            "Email account {account_id}: quotaFullDate could not be kept, or its users told it is full (tried again at \
             the next check): {err}"
        ),
    }
    Ok(over)
}

/// Set (`full`) or clear `EmailAccountSync.quotaFullDate` of `account_id` in a transaction of its own (the account's row
/// locked, as the one place that orders two checks): true when it changed,
/// so a change is told once though several sessions find it. A mark set runs `tell` in that same transaction, so the
/// notice is stored and sent at its commit and the mark and the notice are kept or lost together: whatever transaction
/// the caller is in, a notice that fails leaves the account unmarked, to be marked and told at the next check.
pub(super) fn mark_full(
    facade: &EntityFacade,
    account_id: &str,
    full: bool,
    tell: impl FnOnce() -> Result<(), LibError>,
) -> Result<bool, LibError> {
    force_new(facade, || {
        if facade
            .find(ACCOUNT)?
            .eq("emailAccountId", Value::string(account_id))
            .for_update(true)
            .disable_authz()
            .one()?
            .is_none()
        {
            return Ok(false);
        }
        let marked = facade
            .find(super::sync::ACCOUNT_SYNC)?
            .eq("emailAccountId", Value::string(account_id))
            .disable_authz()
            .one()?
            .is_some_and(|sync| !field_text(&sync, "quotaFullDate").is_empty());
        if marked == full {
            return Ok(false);
        }
        super::sync::write_account_sync(
            facade,
            account_id,
            vec![(
                "quotaFullDate",
                if full { stamp_millis(now_millis()) } else { Value::Null },
            )],
        )?;
        if full {
            tell()?;
        }
        Ok(true)
    })
}

/// Tell the users of `account_id` (its owner and members) that it is full. In the current context and transaction.
fn notify_full(account_id: &str, address: &str, used: i64, quota: i64) -> Result<(), LibError> {
    let users = account_users(account_id)?;
    if users.is_empty() {
        return Ok(());
    }
    // plain text: an address holds no template
    let clean = |text: &str| text.replace(['$', '{', '}'], "");
    let mut message = moqui_lib::object::ValueMap::default();
    message.insert("emailAccountId".to_string(), Value::string(account_id));
    message.insert("emailAddress".to_string(), Value::string(address));
    message.insert("usedBytes".to_string(), Value::I64(used));
    message.insert("quotaBytes".to_string(), Value::I64(quota));
    moqui_core::notify::NotificationMessage::new()
        .topic(FULL_TOPIC)
        .user_ids(users)
        .notification_type("warning")
        .message_map(message)
        .title(format!(
            "Mailbox {} is full: new mail waits until you delete some",
            clean(address)
        ))
        .send()
        .map_err(|err| LibError::new(err.message().to_string()))
}

/// The job `check#FullMailboxes`: check each account marked full (`quotaFullDate`) again, which clears the mark of one
/// that has room now, so its mail comes again. Each account is on its own; one that fails is logged.
///
/// # Errors
///
/// Returns an error when the marked accounts cannot be read.
pub(super) fn check_full_mailboxes(
    _parameters: &std::collections::BTreeMap<String, Value>,
    facade: &EntityFacade,
) -> Result<std::collections::BTreeMap<String, Value>, LibError> {
    // the accounts with their sync state, those marked full
    let marked = facade
        .find(super::sync::ACCOUNT_AND_SYNC)?
        .condition(Condition::is_not_null("quotaFullDate"))
        .disable_authz()
        .list()?;
    let mut cleared = 0_i64;
    for row in marked.values() {
        match over_quota_of(facade, row) {
            Ok(false) => cleared += 1,
            Ok(true) => {}
            Err(err) => tracing::error!(
                "Email account {}: its mailbox quota could not be checked: {err}",
                field_text(row, "emailAccountId")
            ),
        }
    }
    let mut out = std::collections::BTreeMap::new();
    out.insert("clearedCount".to_string(), Value::I64(cleared));
    Ok(out)
}

/// The hosted or shared account mail to `address` goes to, or none when no account takes it. `delimiters` are the
/// plus-addressing characters (`+` by default); empty turns plus addressing off.
///
/// # Errors
///
/// Returns an error when the database cannot be read; the listener answers that with a temporary failure.
pub fn find_recipient(facade: &EntityFacade, address: &str, delimiters: &str) -> Result<Option<String>, LibError> {
    for candidate in &recipient_candidates(address, delimiters) {
        if let Some(id) = by_account_address(facade, candidate)? {
            return Ok(Some(id));
        }
        if let Some(id) = by_identity_address(facade, candidate)? {
            return Ok(Some(id));
        }
    }
    Ok(None)
}

/// The addresses a recipient is looked up by, in order: the address in lower case, then without its plus tag (the
/// part of the local part from the first of `delimiters`). None for an address without a local part and a domain.
#[must_use]
pub fn recipient_candidates(address: &str, delimiters: &str) -> Vec<String> {
    let address = address.trim().to_lowercase();
    let Some((local, domain)) = address.rsplit_once('@') else {
        return Vec::new();
    };
    if local.is_empty() || domain.is_empty() {
        return Vec::new();
    }
    let mut candidates = vec![address.clone()];
    if let Some((base, _)) = local
        .split_once(|ch| delimiters.contains(ch))
        .filter(|(base, _)| !base.is_empty())
    {
        candidates.push(format!("{base}@{domain}"));
    }
    candidates
}

/// Whether the listener delivers to an account of this kind and status: hosted or shared, not removed, with no
/// incoming (IMAP or POP) server, since an account the sync feeds would get every message twice.
fn kind_receives(kind: &str, status: &str, has_store_server: bool) -> bool {
    KINDS.contains(&kind) && status != "EasRemoved" && !has_store_server
}

/// Whether the listener delivers to this account: hosted or shared, not removed, no incoming server.
fn receives(facade: &EntityFacade, row: &EntityValue) -> Result<bool, LibError> {
    let kind = field_text(row, "accountKindEnumId");
    if !kind_receives(&kind, &field_text(row, "statusId"), false) {
        return Ok(false);
    }
    Ok(account_info(facade, row)?.server.is_none())
}

/// What routing reads of an `EmailAccount`.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct RecipientAccount {
    pub email_account_id: String,
    pub email_address: String,
    pub account_kind_enum_id: String,
    pub status_id: String,
    /// Its `EmailServer` has a `storeHost`: the sync feeds it.
    pub has_store_server: bool,
    /// Its `quotaFullDate` is set: its local node found it over its mailbox quota ([`over_quota`]).
    pub quota_full: bool,
}

/// What routing reads of an `EmailIdentity`.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct RecipientIdentity {
    pub email_identity_id: String,
    pub email_address: String,
    pub email_account_id: String,
}

/// [`find_recipient`] from copies of the rows held in memory (an edge node's replicated `mailRecipients`), by the
/// same rules: an account's own address first, then an identity's, each for the address and then without its plus
/// tag; the account made first wins when several claim one address.
#[derive(Clone, Debug, Default)]
pub struct RecipientMap {
    /// Lower-case address → the ids of the accounts with it as their address that the listener delivers to.
    by_account: HashMap<String, Vec<String>>,
    /// Lower-case address → (identity id, account id) of the identities with it whose account takes mail.
    by_identity: HashMap<String, Vec<(String, String)>>,
    /// The accounts marked full ([`RecipientAccount::quota_full`]).
    full: HashSet<String>,
}

impl RecipientMap {
    #[must_use]
    pub fn new(accounts: &[RecipientAccount], identities: &[RecipientIdentity]) -> Self {
        let mut map = Self::default();
        let mut receiving = HashSet::new();
        for account in accounts {
            if !kind_receives(
                &account.account_kind_enum_id,
                &account.status_id,
                account.has_store_server,
            ) {
                continue;
            }
            receiving.insert(account.email_account_id.as_str());
            if account.quota_full {
                map.full.insert(account.email_account_id.clone());
            }
            let address = account.email_address.trim().to_lowercase();
            if !address.is_empty() {
                map.by_account
                    .entry(address)
                    .or_default()
                    .push(account.email_account_id.clone());
            }
        }
        for identity in identities {
            let address = identity.email_address.trim().to_lowercase();
            if address.is_empty() || !receiving.contains(identity.email_account_id.as_str()) {
                continue;
            }
            map.by_identity
                .entry(address)
                .or_default()
                .push((identity.email_identity_id.clone(), identity.email_account_id.clone()));
        }
        for ids in map.by_account.values_mut() {
            ids.sort_by(|left, right| made_order(left, right));
        }
        for identities in map.by_identity.values_mut() {
            identities.sort_by(|left, right| made_order(&left.0, &right.0));
        }
        map
    }

    /// The account mail to `address` goes to, or none.
    #[must_use]
    pub fn find(&self, address: &str, delimiters: &str) -> Option<String> {
        for candidate in &recipient_candidates(address, delimiters) {
            if let Some(ids) = self.by_account.get(candidate) {
                if let Some(id) = first_claim(ids.clone(), candidate, "its address") {
                    return Some(id);
                }
            }
            if let Some(identities) = self.by_identity.get(candidate) {
                let mut ids: Vec<String> = Vec::new();
                for (_, account_id) in identities {
                    if !ids.contains(account_id) {
                        ids.push(account_id.clone());
                    }
                }
                if let Some(id) = first_claim(ids, candidate, "an identity") {
                    return Some(id);
                }
            }
        }
        None
    }

    /// Whether account `account_id` is marked full: an edge node answers its recipients 452, as its local node does.
    #[must_use]
    pub fn is_full(&self, account_id: &str) -> bool {
        self.full.contains(account_id)
    }

    /// The number of addresses it knows, accounts' and identities'.
    #[must_use]
    pub fn len(&self) -> usize {
        self.by_account.len() + self.by_identity.len()
    }

    #[must_use]
    pub fn is_empty(&self) -> bool {
        self.by_account.is_empty() && self.by_identity.is_empty()
    }
}

/// The server entity, whose `storeHost` makes an account one the sync feeds.
const EDGE_SERVER: &str = "moqui.basic.email.EmailServer";
/// An account's sync state, whose `quotaFullDate` makes the edge node refuse its mail (replicated in `mailRecipients`).
const ACCOUNT_SYNC_REPLICA: &str = "moqui.basic.email.EmailAccountSync";

fn replica_field(fields: &serde_json::Value, name: &str) -> String {
    match &fields[name] {
        serde_json::Value::String(text) => text.clone(),
        serde_json::Value::Null => String::new(),
        other => other.to_string(),
    }
}

/// The recipients of each local node from an edge node's copies of its `mailRecipients` (plans/archive/Edge-Node.md §5.4):
/// the edge node's listener answers `RCPT TO` from them, and its MTA queues mail to them back to the local node.
#[must_use]
pub fn recipient_maps(values: &[moqui_core::edge::replica::ReplicaValue]) -> Vec<(String, RecipientMap)> {
    // each account with its server's id, until the servers are all read
    let mut accounts: std::collections::BTreeMap<&str, Vec<(RecipientAccount, String)>> =
        std::collections::BTreeMap::new();
    let mut identities: std::collections::BTreeMap<&str, Vec<RecipientIdentity>> = std::collections::BTreeMap::new();
    let mut stores: HashSet<(&str, String)> = HashSet::new();
    // the accounts marked full, from the copies of their sync state (EmailAccountSync.quotaFullDate)
    let mut full: HashSet<(&str, String)> = HashSet::new();
    for value in values {
        let node = value.paired_node_id.as_str();
        match value.entity_name.as_str() {
            ACCOUNT_SYNC_REPLICA => {
                if !replica_field(&value.fields, "quotaFullDate").trim().is_empty() {
                    full.insert((node, replica_field(&value.pk, "emailAccountId")));
                }
            }
            ACCOUNT => accounts.entry(node).or_default().push((
                RecipientAccount {
                    email_account_id: replica_field(&value.pk, "emailAccountId"),
                    email_address: replica_field(&value.fields, "emailAddress"),
                    account_kind_enum_id: replica_field(&value.fields, "accountKindEnumId"),
                    status_id: replica_field(&value.fields, "statusId"),
                    has_store_server: false,
                    quota_full: false,
                },
                replica_field(&value.fields, "emailServerId"),
            )),
            IDENTITY => identities.entry(node).or_default().push(RecipientIdentity {
                email_identity_id: replica_field(&value.pk, "emailIdentityId"),
                email_address: replica_field(&value.fields, "emailAddress"),
                email_account_id: replica_field(&value.fields, "emailAccountId"),
            }),
            EDGE_SERVER if !replica_field(&value.fields, "storeHost").trim().is_empty() => {
                stores.insert((node, replica_field(&value.pk, "emailServerId")));
            }
            _ => {}
        }
    }
    let mut names: Vec<&str> = accounts.keys().chain(identities.keys()).copied().collect();
    names.sort_unstable();
    names.dedup();
    let mut nodes = Vec::with_capacity(names.len());
    for node in names {
        let node_accounts: Vec<RecipientAccount> = accounts
            .remove(node)
            .unwrap_or_default()
            .into_iter()
            .map(|(mut account, server)| {
                account.has_store_server = !server.is_empty() && stores.contains(&(node, server));
                account.quota_full = full.contains(&(node, account.email_account_id.clone()));
                account
            })
            .collect();
        let node_identities = identities.remove(node).unwrap_or_default();
        nodes.push((node.to_string(), RecipientMap::new(&node_accounts, &node_identities)));
    }
    nodes
}

/// Sequenced ids in the order they were made: shorter first, then by text.
fn made_order(left: &str, right: &str) -> std::cmp::Ordering {
    left.len().cmp(&right.len()).then_with(|| left.cmp(right))
}

/// The first of the accounts that claim `address`, with a warning when there are more.
fn first_claim(mut ids: Vec<String>, address: &str, how: &str) -> Option<String> {
    ids.dedup();
    if ids.len() > 1 {
        tracing::warn!(
            "Mail to {address} goes to email account {}, the first of the accounts with it as {how}: {}",
            ids[0],
            ids.join(", ")
        );
    }
    ids.into_iter().next()
}

fn by_account_address(facade: &EntityFacade, address: &str) -> Result<Option<String>, LibError> {
    let rows = facade
        .find(ACCOUNT)?
        .condition(Condition::ignore_case(Condition::equals(
            "emailAddress",
            Value::string(address),
        )))
        .condition(Condition::is_in(
            "accountKindEnumId",
            KINDS.iter().map(|kind| Value::string(*kind)).collect(),
        ))
        .list()?;
    let mut ids = Vec::new();
    for row in rows.values() {
        if receives(facade, row)? {
            ids.push(field_text(row, "emailAccountId"));
        }
    }
    ids.sort_by(|left, right| made_order(left, right));
    Ok(first_claim(ids, address, "its address"))
}

fn by_identity_address(facade: &EntityFacade, address: &str) -> Result<Option<String>, LibError> {
    let rows = facade
        .find(IDENTITY)?
        .condition(Condition::ignore_case(Condition::equals(
            "emailAddress",
            Value::string(address),
        )))
        .select_field("emailIdentityId")
        .select_field("emailAccountId")
        .list()?;
    let mut identities: Vec<(String, String)> = rows
        .values()
        .iter()
        .map(|row| (field_text(row, "emailIdentityId"), field_text(row, "emailAccountId")))
        .filter(|(_, account)| !account.is_empty())
        .collect();
    identities.sort_by(|left, right| made_order(&left.0, &right.0));
    let mut ids: Vec<String> = Vec::new();
    for (_, account_id) in identities {
        if ids.contains(&account_id) {
            continue;
        }
        if let Some(row) = find_one(facade, ACCOUNT, "emailAccountId", &account_id)? {
            if receives(facade, &row)? {
                ids.push(account_id);
            }
        }
    }
    Ok(first_claim(ids, address, "an identity"))
}

/// The SMTP session a message came in, for its trace fields.
#[derive(Clone, Debug, Default)]
pub struct Envelope {
    /// `MAIL FROM`, empty for a bounce (the null reverse path).
    pub mail_from: String,
    /// The client's `EHLO` or `HELO` name.
    pub helo: String,
    /// The client's address (the gateway's, or the one its PROXY header named).
    pub client_ip: String,
    /// The `with` protocol of the Received field (RFC 3848, 6531): `SMTP`, `ESMTP`, `ESMTPS`, `LMTP`, `UTF8SMTPS` and
    /// so on.
    pub protocol: String,
    pub session_id: String,
    /// This server's name.
    pub hostname: String,
    /// The DSN `RET` of `MAIL FROM` (`FULL` or `HDRS`), empty for none.
    pub dsn_ret: String,
    /// The DSN `ENVID` of `MAIL FROM`, decoded from xtext, empty for none.
    pub dsn_envid: String,
}

/// What the listener was told to trust.
#[derive(Clone, Debug, Default)]
pub struct Options {
    /// The gateway's spam verdict fields (`X-Spam-Flag`, `X-Spam-Status`): mail one of them says yes to goes to Junk.
    pub spam_headers: Vec<String>,
    /// The gateway's authserv-id: only its `Authentication-Results` are kept. Empty keeps them all as they came.
    pub authserv_id: String,
}

/// The plus-addressing characters of an `smtp-server` `plus-separator` setting: `none` turns plus addressing off, and
/// whitespace and `@` are not separators.
#[must_use]
pub fn plus_separator(setting: &str) -> String {
    if setting.trim().eq_ignore_ascii_case("none") {
        return String::new();
    }
    setting.chars().filter(|ch| !ch.is_whitespace() && *ch != '@').collect()
}

/// What delivery trusts and the plus-addressing characters, from the conf's `smtp-server` as the listener reads them:
/// for mail the listener of an edge node queued, delivered here. Its `authserv-id`, when empty on an edge node or in
/// internet mode, is its hostname ([`crate::mx::hostname`]).
#[must_use]
pub fn listener_options(factory: &moqui_core::context::ExecutionContextFactory) -> (Options, String) {
    let setting = |name: &str| factory.conf_setting("smtp-server", name);
    let authserv_id = match setting("authserv-id") {
        id if !id.is_empty() => id,
        _ if factory.conf_flag("smtp-server", "internet", false) || moqui_core::edge::settings(factory).edge_node() => {
            crate::mx::hostname()
        }
        _ => String::new(),
    };
    let options = Options {
        spam_headers: setting("spam-headers")
            .split(',')
            .map(str::trim)
            .filter(|name| !name.is_empty())
            .map(str::to_string)
            .collect(),
        authserv_id,
    };
    (options, plus_separator(&setting("plus-separator")))
}

/// Why a node that receives mail without a listener of its own should set `smtp-server` `authserv-id`, when it is empty
/// (`authserv_id`): it is paired with an edge node (`paired`), whose mail it delivers here keeping every
/// `Authentication-Results` as it came unless the edge node names an authserv-id of its own, or it syncs mail from an
/// IMAP or POP3 server (`synced`, asked only when needed), whose fields an application trusts only under the
/// provider's authserv-id named here. None when it is set or neither holds.
pub fn authserv_warning(authserv_id: &str, paired: bool, synced: impl FnOnce() -> bool) -> Option<&'static str> {
    if !authserv_id.trim().is_empty() {
        return None;
    }
    if paired {
        return Some(
            "smtp-server@authserv-id is empty on a node paired with an edge node: mail the edge node passes on \
             without an authserv-id of its own keeps every Authentication-Results as it came, a forged one too; set it \
             to the edge node's (its smtp-server@authserv-id, else its smtp-server@hostname)",
        );
    }
    if synced() {
        return Some(
            "smtp-server@authserv-id is empty on a node that syncs mail from an IMAP or POP3 server: no \
             Authentication-Results of the synced mail is told from a forged one; set it to the provider's authserv-id",
        );
    }
    None
}

/// An account and the recipient addresses that named it.
#[derive(Clone, Debug, Default)]
pub struct Recipients {
    pub email_account_id: String,
    pub addresses: Vec<String>,
    /// The DSN parameters of those of `addresses` that had any.
    pub dsn: Vec<RecipientDsn>,
}

/// The DSN parameters of one `RCPT TO` (RFC 3461).
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct RecipientDsn {
    pub address: String,
    /// `NOTIFY` in upper case: `NEVER`, or some of `SUCCESS`, `FAILURE` and `DELAY` joined by commas; empty for none.
    pub notify: String,
    /// `ORCPT` decoded from xtext, with its address type: `rfc822;sales@example.com`; empty for none.
    pub original: String,
}

impl RecipientDsn {
    /// Whether the sender asked to hear of the delivery.
    #[must_use]
    pub fn wants_success(&self) -> bool {
        self.notify.split(',').any(|word| word == "SUCCESS")
    }
}

/// What became of the message in one account.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Outcome {
    Stored {
        email_message_id: String,
        junk: bool,
    },
    /// The account had the message already: the gateway sent it again after a temporary failure.
    Duplicate,
    /// The account was removed after `RCPT TO`; there is nothing to retry.
    Gone,
}

/// The message in one account: an error is a store that failed.
#[derive(Debug)]
pub struct Delivery {
    pub email_account_id: String,
    pub result: Result<Outcome, String>,
}

/// The message in each account, with the gateway's verdicts.
#[derive(Debug, Default)]
pub struct Report {
    pub deliveries: Vec<Delivery>,
    /// The gateway marked it as spam.
    pub spam: bool,
    /// The trusted `Authentication-Results` in short (`spf=pass dkim=pass dmarc=pass`), for the log.
    pub authentication: String,
}

impl Report {
    /// Some account could not store it: the listener answers 451 and the gateway tries again later.
    #[must_use]
    pub fn store_failed(&self) -> bool {
        self.deliveries.iter().any(|delivery| delivery.result.is_err())
    }
}

/// Store `raw` (the message as `DATA` brought it) for each account of `recipients` and run what new mail runs.
///
/// # Errors
///
/// Returns why when the message is not mail (no header fields), a permanent refusal.
pub fn deliver(
    facade: &EntityFacade,
    raw: &[u8],
    envelope: &Envelope,
    recipients: &[Recipients],
    options: &Options,
) -> Result<Report, String> {
    let (head, body) = split_head(raw);
    let fields = header_fields(head);
    if fields.is_empty() {
        return Err("the message has no header fields".to_string());
    }
    parse_message(raw)?;
    let head_text = String::from_utf8_lossy(head);
    let spam = options
        .spam_headers
        .iter()
        .any(|name| says_yes(&header_value(&head_text, name)));
    let authserv_id = options.authserv_id.trim().to_ascii_lowercase();
    let mut kept: Vec<&[u8]> = Vec::with_capacity(fields.len());
    let mut results: Vec<String> = Vec::new();
    for field in fields {
        let (name, value) = field_name_value(field);
        if name.eq_ignore_ascii_case("Return-Path") {
            continue;
        }
        if name.eq_ignore_ascii_case("Authentication-Results") {
            if !authserv_id.is_empty() && authserv_of(&value) != authserv_id {
                continue;
            }
            results.push(value);
        }
        kept.push(field);
    }
    // internal mail (plans/archive/Edge-Node.md §5.4): a signature of this node's own key verified against that key, with no
    // DNS query, unless a trusted field reports DKIM already
    let internal = if results.iter().any(|value| value.to_ascii_lowercase().contains("dkim=")) {
        None
    } else {
        let authserv = if envelope.hostname.trim().is_empty() {
            "localhost"
        } else {
            envelope.hostname.trim()
        };
        super::auth::verify_internal(raw, authserv)
    };
    if let Some(field) = &internal {
        kept.insert(0, field.as_bytes());
        let (_, value) = field_name_value(field.as_bytes());
        results.push(value);
    }
    let authentication = verdict(&results);
    let mut report = Report {
        deliveries: Vec::new(),
        spam,
        authentication,
    };
    let mut seen = HashSet::new();
    for recipient in recipients {
        if !seen.insert(recipient.email_account_id.clone()) {
            continue;
        }
        let result = deliver_one(facade, &kept, body, envelope, recipient, spam);
        if let Err(text) = &result {
            tracing::error!(
                account = %recipient.email_account_id,
                "Could not store the mail of SMTP session {} for email account {}: {text}",
                envelope.session_id,
                recipient.email_account_id
            );
        }
        report.deliveries.push(Delivery {
            email_account_id: recipient.email_account_id.clone(),
            result,
        });
    }
    send_delivered_notice(facade, head, envelope, recipients, &report, &authserv_id, &results);
    Ok(report)
}

/// The "delivered" DSN for the recipients that asked for one (`NOTIFY=SUCCESS`) and whose account stored the message
/// now (not a `Duplicate`: that was told when it was stored), when `results` (the trusted `Authentication-Results`)
/// authenticate the envelope sender ([`notice_authenticated`]). A failure is logged; the mail stays delivered.
fn send_delivered_notice(
    facade: &EntityFacade,
    head: &[u8],
    envelope: &Envelope,
    recipients: &[Recipients],
    report: &Report,
    authserv_id: &str,
    results: &[String],
) {
    let stored = |account: &str| {
        report.deliveries.iter().any(|delivery| {
            delivery.email_account_id == account && matches!(delivery.result, Ok(Outcome::Stored { .. }))
        })
    };
    let mut told: Vec<&RecipientDsn> = Vec::new();
    let mut accounts: Vec<&str> = Vec::new();
    for recipient in recipients {
        if !stored(&recipient.email_account_id) {
            continue;
        }
        for dsn in recipient.dsn.iter().filter(|dsn| dsn.wants_success()) {
            if !told.iter().any(|seen| seen.address == dsn.address) {
                told.push(dsn);
                accounts.push(&recipient.email_account_id);
            }
        }
    }
    if told.is_empty() {
        return;
    }
    let sender = envelope.mail_from.trim();
    if sender.is_empty() || !sender.contains('@') {
        // a bounce or a sender with no domain: nothing to tell (RFC 3461 section 6.2 for the null reverse path)
        return;
    }
    if !notice_authenticated(authserv_id, results, sender) {
        tracing::info!(
            "The delivered notice of SMTP session {} to <{}> is not sent: the sender is not authenticated (no trusted \
             spf=pass or aligned dmarc=pass)",
            envelope.session_id,
            trace_text(sender)
        );
        return;
    }
    let date = jiff::ZonedDateTime::now()
        .strftime("%a, %d %b %Y %H:%M:%S %z")
        .to_string();
    let raw = delivered_report(head, envelope, &told, &date);
    let mut server_id = String::new();
    for account in &accounts {
        if let Ok(Some(row)) = find_one(facade, ACCOUNT, "emailAccountId", account) {
            server_id = field_text(&row, "emailServerId");
            if !server_id.is_empty() {
                break;
            }
        }
    }
    let addresses = told
        .iter()
        .map(|dsn| dsn.address.as_str())
        .collect::<Vec<_>>()
        .join(", ");
    if server_id.is_empty() {
        tracing::warn!(
            "The delivered notice of SMTP session {} to <{}> for {addresses} is not sent: no account of theirs has an \
             outgoing server",
            envelope.session_id,
            trace_text(sender)
        );
        return;
    }
    let from = format!("MAILER-DAEMON@{}", trace_text(&envelope.hostname));
    match super::implementation::send_built(facade, &server_id, &from, sender, DELIVERED_SUBJECT, &raw) {
        Ok(()) => tracing::info!(
            "SMTP session {} sent the delivered notice for {addresses} to <{}>",
            envelope.session_id,
            trace_text(sender)
        ),
        Err(err) => tracing::error!(
            "The delivered notice of SMTP session {} to <{}> for {addresses} was not sent: {err}",
            envelope.session_id,
            trace_text(sender)
        ),
    }
}

const DELIVERED_SUBJECT: &str = "Delivery Status Notification (delivered)";

/// Whether a delivered notice may go to `mail_from` (SEC-MAIL-06): `authserv_id` is set, so `results` are only the
/// fields this server or its gateway wrote, and they show `spf=pass` (the envelope sender's domain passed SPF: for a
/// non-empty MAIL FROM mail-auth checks it, not the HELO name) or `dmarc=pass` with its `header.from` aligned with the
/// envelope sender's domain ([`relaxed_aligned`]). `dmarc=pass` alone authenticates the header From, not the address
/// the notice goes to.
pub(crate) fn notice_authenticated(authserv_id: &str, results: &[String], mail_from: &str) -> bool {
    if authserv_id.trim().is_empty() {
        return false;
    }
    // the result word of an entry: `pass` of `spf=pass smtp.mailfrom=a.org`
    let result_of = |entry: &str| {
        entry
            .split_whitespace()
            .next()
            .and_then(|token| token.split_once('='))
            .map(|(_, result)| result.to_ascii_lowercase())
            .unwrap_or_default()
    };
    if first_entry(results, "spf").is_some_and(|entry| result_of(&entry) == "pass") {
        return true;
    }
    let Some(dmarc) = first_entry(results, "dmarc") else {
        return false;
    };
    let mut words = dmarc.split_whitespace();
    if words.next().map(result_of).as_deref() != Some("pass") {
        return false;
    }
    let header_from = words
        .filter_map(|word| word.split_once('='))
        .find(|(property, _)| property.eq_ignore_ascii_case("header.from"))
        .map(|(_, domain)| domain.trim_matches('"').to_string())
        .unwrap_or_default();
    let sender_domain = mail_from.rsplit_once('@').map(|(_, domain)| domain).unwrap_or_default();
    relaxed_aligned(&header_from, sender_domain)
}

/// The first `method` entry (`dmarc=pass header.from=a.org`) of these `Authentication-Results` values, with its
/// comments taken out, so that text inside one is never read as a property.
fn first_entry(values: &[String], method: &str) -> Option<String> {
    for value in values {
        for part in entries(value).into_iter().skip(1) {
            let part = without_comments(part);
            let named = part
                .split_whitespace()
                .next()
                .and_then(|token| token.split_once('='))
                .is_some_and(|(name, _)| name.eq_ignore_ascii_case(method));
            if named {
                return Some(part.trim().to_string());
            }
        }
    }
    None
}

/// `text` with its RFC 5322 comments (parenthesized, nested, outside quoted strings) taken out.
fn without_comments(text: &str) -> String {
    let mut out = String::with_capacity(text.len());
    let (mut quoted, mut escaped, mut comment) = (false, false, 0usize);
    for ch in text.chars() {
        if escaped {
            escaped = false;
            if comment == 0 {
                out.push(ch);
            }
            continue;
        }
        match ch {
            '\\' if quoted || comment > 0 => {
                escaped = true;
                if comment == 0 {
                    out.push(ch);
                }
                continue;
            }
            '"' if comment == 0 => quoted = !quoted,
            '(' if !quoted => {
                comment += 1;
                out.push(' ');
                continue;
            }
            ')' if !quoted && comment > 0 => {
                comment -= 1;
                continue;
            }
            _ => {}
        }
        if comment == 0 {
            out.push(ch);
        }
    }
    out
}

/// Whether two domains are aligned in DMARC's relaxed mode, as far as it can be told with no DNS query: the same
/// domain, or one a subdomain of the other. Siblings under one organizational domain (`a.example.com`,
/// `b.example.com`) need the public suffix walk and are not counted aligned, so this errs toward no notice.
pub(crate) fn relaxed_aligned(first: &str, second: &str) -> bool {
    let tidy = |domain: &str| domain.trim().trim_end_matches('.').to_ascii_lowercase();
    let (first, second) = (tidy(first), tidy(second));
    if !first.contains('.') || !second.contains('.') {
        return false;
    }
    first == second || first.ends_with(&format!(".{second}")) || second.ends_with(&format!(".{first}"))
}

/// The most of the message's header block a delivered notice returns (SEC-MAIL-06): the peer wrote that block, so a
/// notice to the envelope sender it named would otherwise carry its chosen text, megabytes of it.
const MAX_RETURNED_HEAD: usize = 4096;

/// The whole fields of `head` that fit in [`MAX_RETURNED_HEAD`] bytes, from the first.
fn returned_head(head: &[u8]) -> Vec<u8> {
    let mut out = Vec::new();
    for field in header_fields(head) {
        if out.len() + field.len() > MAX_RETURNED_HEAD {
            break;
        }
        out.extend_from_slice(field);
    }
    out
}

/// A "delivered" `multipart/report` (RFC 3464) for `told`, with the header fields of the message that fit in
/// [`MAX_RETURNED_HEAD`] bytes (a delivered notice returns no content, whatever `RET` asked: RFC 3461 section 4.3 is
/// about failures).
pub(crate) fn delivered_report(head: &[u8], envelope: &Envelope, told: &[&RecipientDsn], date: &str) -> Vec<u8> {
    let hostname = trace_text(&envelope.hostname);
    let boundary = format!("{}.dsn/{hostname}", trace_text(&envelope.session_id));
    let mut out = String::new();
    out.push_str(&format!(
        "From: Mail Delivery System <MAILER-DAEMON@{hostname}>\r\nTo: <{}>\r\nSubject: {DELIVERED_SUBJECT}\r\n\
         Date: {date}\r\nMessage-ID: <{}.dsn@{hostname}>\r\nAuto-Submitted: auto-replied\r\nMIME-Version: 1.0\r\n\
         Content-Type: multipart/report; report-type=delivery-status;\r\n\tboundary=\"{boundary}\"\r\n\r\n",
        trace_text(&envelope.mail_from),
        trace_text(&envelope.session_id),
    ));
    out.push_str(&format!(
        "--{boundary}\r\nContent-Type: text/plain; charset=utf-8\r\n\r\nYour message was delivered to:\r\n\r\n"
    ));
    for dsn in told {
        out.push_str(&format!("  {}\r\n", trace_text(&dsn.address)));
    }
    out.push_str(&format!(
        "\r\n--{boundary}\r\nContent-Type: message/delivery-status\r\n\r\nReporting-MTA: dns; {hostname}\r\n"
    ));
    if !envelope.dsn_envid.is_empty() {
        out.push_str(&format!(
            "Original-Envelope-Id: {}\r\n",
            trace_text(&envelope.dsn_envid)
        ));
    }
    out.push_str(&format!("Arrival-Date: {date}\r\n"));
    for dsn in told {
        out.push_str("\r\n");
        if !dsn.original.is_empty() {
            out.push_str(&format!("Original-Recipient: {}\r\n", trace_text(&dsn.original)));
        }
        out.push_str(&format!(
            "Final-Recipient: rfc822; {}\r\nAction: delivered\r\nStatus: 2.0.0\r\n",
            trace_text(&dsn.address)
        ));
    }
    out.push_str(&format!(
        "\r\n--{boundary}\r\nContent-Type: text/rfc822-headers\r\n\r\n"
    ));
    let mut raw = out.into_bytes();
    let head = returned_head(head);
    raw.extend_from_slice(&head);
    if !head.ends_with(b"\n") {
        raw.extend_from_slice(b"\r\n");
    }
    raw.extend_from_slice(format!("\r\n--{boundary}--\r\n").as_bytes());
    raw
}

fn deliver_one(
    facade: &EntityFacade,
    kept: &[&[u8]],
    body: &[u8],
    envelope: &Envelope,
    recipient: &Recipients,
    spam: bool,
) -> Result<Outcome, String> {
    let account_id = recipient.email_account_id.as_str();
    let failed = |err: LibError| err.to_string();
    let Some(row) = find_one(facade, ACCOUNT, "emailAccountId", account_id).map_err(failed)? else {
        tracing::warn!(
            "Email account {account_id} is gone; the mail of SMTP session {} is not kept for it",
            envelope.session_id
        );
        return Ok(Outcome::Gone);
    };
    if field_text(&row, "statusId") == "EasRemoved" {
        tracing::warn!(
            "Email account {account_id} is removed; the mail of SMTP session {} is not kept for it",
            envelope.session_id
        );
        return Ok(Outcome::Gone);
    }
    let folders = load_folders(facade, account_id).map_err(failed)?;
    let inbox = folders
        .iter()
        .find(|folder| folder.kind == "EfkInbox")
        .ok_or_else(|| format!("email account {account_id} has no Inbox folder"))?;
    let junk = spam
        .then(|| folders.iter().find(|folder| folder.kind == "EfkJunk"))
        .flatten();
    let folder = junk.unwrap_or(inbox);
    let raw = with_trace(kept, body, envelope, recipient);
    let parsed = parse_message(&raw)?;
    if !parsed.message_id.is_empty() {
        let had = facade
            .find(MESSAGE)
            .and_then(|find| {
                find.eq("emailAccountId", Value::string(account_id))
                    .eq("messageId", Value::string(&parsed.message_id))
                    .condition(Condition::is_not_null("receivedDate"))
                    .list()
            })
            .map_err(failed)?;
        if had.iter().any(|row| same_message(row, &parsed, &envelope.mail_from)) {
            tracing::info!(
                "Email account {account_id} has message {} already; SMTP session {} does not store it again",
                parsed.message_id,
                envelope.session_id
            );
            return Ok(Outcome::Duplicate);
        }
    }
    // full since RCPT TO, or queued by an edge node before it was: held, and tried again (SEC-MAIL-07)
    if over_quota_of(facade, &row).map_err(failed)? {
        return Err(format!("email account {account_id} is over its mailbox quota"));
    }
    let received = now_millis();
    let place = Placement {
        account_id,
        folder_id: Some(&folder.id),
        remote_folder_id: None,
        remote_uid: None,
        remote_uidl: None,
        status_id: "ES_RECEIVED",
        read: false,
        flagged: false,
        answered: false,
        received_millis: Some(received),
        server_size: None,
        archived: false,
    };
    // Inbox mail with no email ECA rule to run first: the message and what the account's rules do to it in one
    // transaction-cache frame. When that fails, the message is stored alone and the rules run after it, as apart, so a
    // rule that fails never loses the message. A rule's forward is sent only once the frame commits
    // (deliver#DraftMessage in a transaction), so a frame that fails and rules run again send it once
    // (plans/archive/High-Level-Review.md HL-028).
    let together = junk.is_none() && moqui_core::service::email_rule_count() == 0;
    let mut rules_ran = false;
    let id = if together {
        let stored = force_cache(facade, || {
            let id = store::store_message(facade, &parsed, &place)?;
            run_rules_in_frame(account_id, std::slice::from_ref(&id))?;
            #[cfg(test)]
            if FAIL_AFTER_RULES.with(std::cell::Cell::take) {
                return Err(LibError::new("the frame failed after the rules for the test"));
            }
            Ok(id)
        });
        match stored {
            Ok(id) => {
                rules_ran = true;
                id
            }
            Err(err) => {
                tracing::warn!(
                    "Email account {account_id}: the message and its rules did not commit together ({err}); storing \
                     the message alone"
                );
                force_cache(facade, || store::store_message(facade, &parsed, &place)).map_err(failed)?
            }
        }
    } else {
        force_cache(facade, || store::store_message(facade, &parsed, &place)).map_err(failed)?
    };
    if junk.is_none() {
        let server_id = field_text(&row, "emailServerId");
        let ids = vec![id.clone()];
        step(account_id, "email ECAs", || {
            run_stored_ecas(
                facade,
                &StoredMessage {
                    raw: &raw,
                    server_id: &server_id,
                    account_id,
                    email_message_id: &id,
                    received_millis: Some(received),
                    seen: false,
                    answered: false,
                    flagged: false,
                },
            );
        });
        if !rules_ran {
            step(account_id, "rules", || run_rules(account_id, &ids));
        }
        step(account_id, "new mail", || after_new_mail(account_id, &ids));
    }
    step(account_id, "counts", || publish_counts(account_id));
    Ok(Outcome::Stored {
        email_message_id: id,
        junk: junk.is_some(),
    })
}

/// Whether a stored message of the account is this one sent again (a gateway's retry after a temporary failure): the
/// same envelope sender (the `Return-Path` its trace wrote first) and the same content, not only the same Message-ID,
/// which any sender may write; another message with a known id is stored beside the first (SEC-MAIL-08).
fn same_message(row: &EntityValue, parsed: &store::Parsed, mail_from: &str) -> bool {
    let return_path = format!("Return-Path: <{}>", trace_text(mail_from));
    field_text(row, "headersString").starts_with(&return_path)
        && field_text(row, "subject") == parsed.subject
        && field_text(row, "fromAddress") == parsed.from_address
        && field_text(row, "body") == parsed.html.as_deref().unwrap_or_default()
        && field_text(row, "bodyText") == parsed.text.as_deref().unwrap_or_default()
}

#[cfg(test)]
thread_local! {
    /// A test's failure of the next store-and-rules frame on this thread, after the rules ran in it.
    pub(super) static FAIL_AFTER_RULES: std::cell::Cell<bool> = const { std::cell::Cell::new(false) };
}

/// A step after the store, which logs its own failures; a panic is logged here and the delivery goes on.
fn step(account_id: &str, name: &str, run: impl FnOnce()) {
    if let Err(payload) = std::panic::catch_unwind(std::panic::AssertUnwindSafe(run)) {
        tracing::error!(
            "The {name} step on new mail of email account {account_id} failed: {}",
            moqui_core::service::pool::panic_text(payload.as_ref())
        );
    }
}

/// The header block (each field with its line end) and the rest (from the empty line on).
pub(crate) fn split_head(raw: &[u8]) -> (&[u8], &[u8]) {
    let mut start = 0;
    while start < raw.len() {
        let end = raw[start..]
            .iter()
            .position(|byte| *byte == b'\n')
            .map_or(raw.len(), |at| start + at + 1);
        let line = &raw[start..end];
        if line == b"\n" || line == b"\r\n" {
            return (&raw[..start], &raw[start..]);
        }
        start = end;
    }
    (raw, &[])
}

/// The fields of a header block, each with its folded lines and line ends.
pub(crate) fn header_fields(head: &[u8]) -> Vec<&[u8]> {
    let mut fields: Vec<&[u8]> = Vec::new();
    let mut field_start: Option<usize> = None;
    let mut start = 0;
    while start < head.len() {
        let end = head[start..]
            .iter()
            .position(|byte| *byte == b'\n')
            .map_or(head.len(), |at| start + at + 1);
        let continues = matches!(head[start], b' ' | b'\t');
        if !continues {
            if let Some(from) = field_start {
                fields.push(&head[from..start]);
            }
            field_start = Some(start);
        } else if field_start.is_none() {
            // a folded line with no field before it: kept as one of its own
            field_start = Some(start);
        }
        start = end;
    }
    if let Some(from) = field_start {
        fields.push(&head[from..]);
    }
    fields
}

/// A field's name and its unfolded value.
pub(crate) fn field_name_value(field: &[u8]) -> (String, String) {
    let text = String::from_utf8_lossy(field);
    let Some((name, value)) = text.split_once(':') else {
        return (String::new(), String::new());
    };
    let value = value
        .split('\n')
        .map(|line| line.trim_matches(|ch: char| ch == '\r' || ch == ' ' || ch == '\t'))
        .filter(|line| !line.is_empty())
        .collect::<Vec<_>>()
        .join(" ");
    (name.trim().to_string(), value)
}

/// The authserv-id of an `Authentication-Results` value: its first word before the first `;`.
pub(crate) fn authserv_of(value: &str) -> String {
    value
        .split(';')
        .next()
        .and_then(|first| first.split_whitespace().next())
        .unwrap_or_default()
        .to_ascii_lowercase()
}

/// The first result of each method (`spf=pass dkim=pass dmarc=pass`) in these `Authentication-Results` values.
pub(crate) fn verdict(values: &[String]) -> String {
    let mut found: Vec<String> = Vec::new();
    for value in values {
        for part in entries(value).into_iter().skip(1) {
            let Some(token) = part.split_whitespace().next() else {
                continue;
            };
            let Some((method, result)) = token.split_once('=') else {
                continue;
            };
            let method = method.to_ascii_lowercase();
            if !matches!(method.as_str(), "spf" | "dkim" | "dmarc" | "arc") {
                continue;
            }
            if found.iter().any(|seen| seen.starts_with(&format!("{method}="))) {
                continue;
            }
            found.push(format!("{method}={}", result.to_ascii_lowercase()));
        }
    }
    found.join(" ")
}

/// The parts of an `Authentication-Results` value between its `;` (RFC 8601): a `;` inside a quoted string (a
/// property's value, such as a quoted `smtp.mailfrom`) or a comment separates nothing, so what a sender wrote there is
/// never read as a result.
fn entries(value: &str) -> Vec<&str> {
    let mut parts = Vec::new();
    let (mut quoted, mut escaped, mut comment) = (false, false, 0usize);
    let mut start = 0;
    for (index, ch) in value.char_indices() {
        if escaped {
            escaped = false;
            continue;
        }
        match ch {
            '\\' if quoted || comment > 0 => escaped = true,
            '"' if comment == 0 => quoted = !quoted,
            '(' if !quoted => comment += 1,
            ')' if !quoted => comment = comment.saturating_sub(1),
            ';' if !quoted && comment == 0 => {
                parts.push(&value[start..index]);
                start = index + 1;
            }
            _ => {}
        }
    }
    parts.push(&value[start..]);
    parts
}

/// A spam verdict field that says yes: `YES`, `Yes, score=7.2`, `true`.
pub(crate) fn says_yes(value: &str) -> bool {
    let word = value
        .trim()
        .split(|ch: char| !ch.is_ascii_alphanumeric())
        .next()
        .unwrap_or_default()
        .to_ascii_lowercase();
    matches!(word.as_str(), "yes" | "true")
}

/// Text for a trace field: no control characters, at most 200 characters.
fn trace_text(text: &str) -> String {
    text.chars()
        .map(|ch| if ch.is_control() { '?' } else { ch })
        .take(200)
        .collect()
}

/// The message for one account: the trace fields, the fields kept, then the body.
pub(crate) fn with_trace(kept: &[&[u8]], body: &[u8], envelope: &Envelope, recipient: &Recipients) -> Vec<u8> {
    let addresses = recipient.addresses.as_slice();
    let mut out = Vec::with_capacity(body.len() + 1024);
    let mut push = |line: String| out.extend_from_slice(line.as_bytes());
    push(format!("Return-Path: <{}>\r\n", trace_text(&envelope.mail_from)));
    for address in addresses {
        push(format!("Delivered-To: {}\r\n", trace_text(address)));
    }
    for dsn in recipient.dsn.iter().filter(|dsn| !dsn.original.is_empty()) {
        push(format!("Original-Recipient: {}\r\n", trace_text(&dsn.original)));
    }
    let date = jiff::ZonedDateTime::now()
        .strftime("%a, %d %b %Y %H:%M:%S %z")
        .to_string();
    let helo = if envelope.helo.trim().is_empty() {
        "unknown".to_string()
    } else {
        trace_text(envelope.helo.trim())
    };
    let protocol = if envelope.protocol.is_empty() {
        "ESMTP"
    } else {
        envelope.protocol.as_str()
    };
    let recipient = match addresses {
        [only] => format!("\r\n\tfor <{}>", trace_text(only)),
        _ => String::new(),
    };
    push(format!(
        "Received: from {helo} ([{}])\r\n\tby {} (mr-moqui) with {} id {}{recipient};\r\n\t{date}\r\n",
        trace_text(&envelope.client_ip),
        trace_text(&envelope.hostname),
        trace_text(protocol),
        trace_text(&envelope.session_id),
    ));
    for field in kept {
        out.extend_from_slice(field);
        if !field.ends_with(b"\n") {
            out.extend_from_slice(b"\r\n");
        }
    }
    out.extend_from_slice(body);
    out
}
