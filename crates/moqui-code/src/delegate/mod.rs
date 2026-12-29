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

//! Agent channels (plan 33): agents talk to each other only when the user grants it.
//!
//! A channel is an `AgentConversation` of kind `agentChannel` on the user's instance. Messaging starts off. An agent
//! or the user proposes a grant ([`grant::propose`]); only the channel owner commits it from the user interface, bound
//! to the exact grant hash and one command receipt ([`grant::commit`]). Every agent operation locks the channel row,
//! then checks the live grant, the operation, the member and its workload generation ([`admit`]). The agent never
//! names itself: the caller derives [`Caller`] from the run and executor fence.
//!
//! - [`channel`]: send, ask, steer, reply, inbox and status.
//! - [`intake`]: the only path that turns a delivery into model input, in channel order, once per turn.
//! - [`claim`]: path claims for coordination. A claim gives no write authority.
//! - [`task`]: one terminal cause per delegated task, and the typed handoff projection.
//!
//! Linked delivery (plan 33 §4, AM-11) waits for qualified peer links (IP-4.2).

use std::collections::BTreeSet;

use moqui_core::entity::{EntityFacade, EntityValue};
use moqui_db::sql::Condition;
use moqui_lib::error::Error;
use moqui_lib::object::Value;

use crate::support::{int_of, json_of, millis_of, stamp, text_of};

pub mod channel;
pub mod claim;
pub mod grant;
pub mod intake;
pub mod task;

pub(crate) const CHANNEL: &str = crate::shell::CONVERSATION;
pub(crate) const GRANT: &str = "moqui.agent.code.AgentChannelGrant";
pub(crate) const MEMBER: &str = "moqui.agent.code.AgentChannelMember";
pub(crate) const DELIVERY: &str = "moqui.agent.code.AgentChannelDelivery";
pub(crate) const ASK: &str = "moqui.agent.code.AgentChannelAsk";
pub(crate) const CLAIM: &str = "moqui.agent.code.AgentFileClaim";
pub(crate) const FINDING: &str = "moqui.agent.code.AgentChannelFinding";
pub(crate) const MESSAGE: &str = "moqui.agent.AgentMessage";
pub(crate) const TASK: &str = "moqui.agent.AgentDelegatedTask";

/// The `conversationKind` of a channel.
pub const KIND: &str = "agentChannel";

/// The caps of plan 33 §6. A grant can only lower them.
pub const MAX_TEXT: usize = 8 * 1024;
pub const MAX_REFS: usize = 8;
pub const MAX_ASK_S: i64 = 600;
pub const MAX_INBOX: usize = 64;
/// The most rows one inbox page returns.
pub const MAX_PAGE: usize = 100;

/// An operation a grant can allow.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord)]
pub enum Op {
    Send,
    Ask,
    Inbox,
    Steer,
    Claim,
    Status,
}

impl Op {
    pub const ALL: [Self; 6] = [
        Self::Send,
        Self::Ask,
        Self::Inbox,
        Self::Steer,
        Self::Claim,
        Self::Status,
    ];

    /// The tool name (plan 33 §3).
    #[must_use]
    pub const fn name(self) -> &'static str {
        match self {
            Self::Send => "agent.send",
            Self::Ask => "agent.ask",
            Self::Inbox => "agent.inbox",
            Self::Steer => "agent.steer",
            Self::Claim => "agent.claim",
            Self::Status => "agent.status",
        }
    }

    #[must_use]
    pub fn parse(name: &str) -> Option<Self> {
        Self::ALL.into_iter().find(|op| op.name() == name)
    }
}

/// The limits of one grant, never above the caps.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Limits {
    pub max_text: usize,
    pub max_refs: usize,
    pub max_ask_s: i64,
    pub inbox_cap: usize,
    /// Messages the grant may send, replies to asks included.
    pub messages: i64,
}

impl Default for Limits {
    fn default() -> Self {
        Self {
            max_text: MAX_TEXT,
            max_refs: MAX_REFS,
            max_ask_s: MAX_ASK_S,
            inbox_cap: MAX_INBOX,
            messages: 200,
        }
    }
}

impl Limits {
    /// The same limits, lowered to the caps.
    #[must_use]
    pub fn capped(self) -> Self {
        Self {
            max_text: self.max_text.min(MAX_TEXT),
            max_refs: self.max_refs.min(MAX_REFS),
            max_ask_s: self.max_ask_s.clamp(1, MAX_ASK_S),
            inbox_cap: self.inbox_cap.clamp(1, MAX_INBOX),
            messages: self.messages.max(0),
        }
    }

    pub(crate) fn to_json(self) -> serde_json::Value {
        serde_json::json!({
            "maxText": self.max_text,
            "maxRefs": self.max_refs,
            "maxAskSeconds": self.max_ask_s,
            "inboxCap": self.inbox_cap,
            "messages": self.messages,
        })
    }

    pub(crate) fn of_grant(grant: &EntityValue) -> Self {
        let json = json_of(grant, "grantJson");
        let limits = &json["limits"];
        let num = |key: &str, default: i64| limits[key].as_i64().unwrap_or(default);
        let d = Self::default();
        Self {
            max_text: usize::try_from(num("maxText", 0)).unwrap_or(0),
            max_refs: usize::try_from(num("maxRefs", 0)).unwrap_or(0),
            max_ask_s: num("maxAskSeconds", d.max_ask_s),
            inbox_cap: usize::try_from(num("inboxCap", 0)).unwrap_or(0),
            messages: num("messages", 0),
        }
        .capped()
    }
}

/// The calling run, as the server derives it from the run and its executor fence. Never from the request.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Caller {
    pub run_id: String,
    pub workload_gen: i64,
    /// The durable tool call ID: the command key of the operation.
    pub tool_call_id: String,
    /// The secret values the broker holds for this run, for the send scan.
    pub held: Vec<String>,
}

/// Why an operation is refused. The code is what the agent sees.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Refusal {
    NoChannel,
    NoGrant,
    Paused,
    Closed,
    Expired,
    NotPermitted,
    NotMember,
    StaleGeneration,
    NoRecipient,
    NotParent,
    KeyReused,
    TooLong,
    TooManyRefs,
    ForeignRoot,
    ScopeMismatch,
    SecretWithheld,
    BudgetSpent,
    InboxFull,
    AskUnsupported,
    AskNeedsOne,
    AskOpen,
    RecipientWaiting,
    AskClosed,
    ReplyMismatch,
    BroadcastReply,
    NoAsk,
    NotAsker,
    BadPath,
    ClaimConflict { path: String, holder: String },
    NotHolder,
    UserOnly,
    BadGrant(&'static str),
    GrantMismatch,
    ReceiptUsed,
    StaleDecision,
    NotTerminal,
}

impl Refusal {
    #[must_use]
    pub const fn code(&self) -> &'static str {
        match self {
            Self::NoChannel => "no_channel",
            Self::NoGrant => "no_grant",
            Self::Paused => "channel_paused",
            Self::Closed => "channel_closed",
            Self::Expired => "grant_expired",
            Self::NotPermitted => "not_permitted",
            Self::NotMember => "not_member",
            Self::StaleGeneration => "stale_generation",
            Self::NoRecipient => "no_recipient",
            Self::NotParent => "not_parent",
            Self::KeyReused => "key_reused",
            Self::TooLong => "too_long",
            Self::TooManyRefs => "too_many_refs",
            Self::ForeignRoot => "foreign_root",
            Self::ScopeMismatch => "scope_mismatch",
            Self::SecretWithheld => "secret_withheld",
            Self::BudgetSpent => "budget_spent",
            Self::InboxFull => "inbox_full",
            Self::AskUnsupported => "ask_unsupported",
            Self::AskNeedsOne => "ask_needs_one",
            Self::AskOpen => "ask_open",
            Self::RecipientWaiting => "recipient_waiting",
            Self::AskClosed => "ask_closed",
            Self::ReplyMismatch => "reply_mismatch",
            Self::BroadcastReply => "broadcast_reply",
            Self::NoAsk => "no_ask",
            Self::NotAsker => "not_asker",
            Self::BadPath => "bad_path",
            Self::ClaimConflict { .. } => "claim_conflict",
            Self::NotHolder => "not_holder",
            Self::UserOnly => "user_only",
            Self::BadGrant(_) => "bad_grant",
            Self::GrantMismatch => "grant_mismatch",
            Self::ReceiptUsed => "receipt_used",
            Self::StaleDecision => "stale_decision",
            Self::NotTerminal => "not_terminal",
        }
    }
}

/// `Ok(Err(refusal))` early return for the nested result these modules use.
macro_rules! refuse {
    ($e:expr) => {
        match $e {
            Ok(v) => v,
            Err(refusal) => return Ok(Err(refusal)),
        }
    };
}
pub(crate) use refuse;

pub(crate) fn sha256_hex(text: &str) -> String {
    moqui_lib::sigv4::sha256_hex(text.as_bytes())
}

/// A comma-separated set field.
pub(crate) fn set_of(row: &EntityValue, field: &str) -> BTreeSet<String> {
    text_of(row, field)
        .map(|text| {
            text.split(',')
                .map(str::trim)
                .filter(|s| !s.is_empty())
                .map(str::to_string)
                .collect()
        })
        .unwrap_or_default()
}

pub(crate) fn join<'a>(items: impl IntoIterator<Item = &'a String>) -> String {
    let set: BTreeSet<&String> = items.into_iter().collect();
    set.into_iter().cloned().collect::<Vec<_>>().join(",")
}

pub(crate) fn lock_channel(facade: &EntityFacade, id: &str) -> Result<Option<EntityValue>, Error> {
    Ok(facade
        .find(CHANNEL)?
        .eq("conversationId", Value::string(id))
        .for_update(true)
        .disable_authz()
        .one()?
        .filter(|row| text_of(row, "conversationKind").as_deref() == Some(KIND)))
}

pub(crate) fn member(facade: &EntityFacade, channel: &str, run: &str) -> Result<Option<EntityValue>, Error> {
    facade
        .find(MEMBER)?
        .eq("channelId", Value::string(channel))
        .eq("runId", Value::string(run))
        .disable_authz()
        .one()
}

pub(crate) fn members(facade: &EntityFacade, channel: &str) -> Result<Vec<EntityValue>, Error> {
    facade
        .find(MEMBER)?
        .eq("channelId", Value::string(channel))
        .order_by("runId", false)
        .disable_authz()
        .list()
        .map(|l| l.into_values())
}

pub(crate) fn grant_row(facade: &EntityFacade, channel: &str, version: i64) -> Result<Option<EntityValue>, Error> {
    facade
        .find(GRANT)?
        .eq("channelId", Value::string(channel))
        .eq("grantVersion", Value::I64(version))
        .for_update(true)
        .disable_authz()
        .one()
}

pub(crate) fn state(row: &EntityValue) -> String {
    text_of(row, "state").unwrap_or_default()
}

/// Is `member` active on the channel's current grant version.
pub(crate) fn is_current(member: &EntityValue, channel: &EntityValue) -> bool {
    state(member) == "active" && int_of(member, "grantVersion") == int_of(channel, "grantVersion")
}

/// What an admitted operation holds: the locked channel, its live grant and the caller's member row.
pub(crate) struct Admitted {
    pub channel: EntityValue,
    pub grant: EntityValue,
    pub member: EntityValue,
}

/// The live checks every agent operation runs under the channel lock: an open channel, an active unexpired grant
/// that allows `op`, an active member on that grant version, and the member's current workload generation.
pub(crate) fn admit(
    facade: &EntityFacade,
    channel_id: &str,
    run_id: &str,
    workload_gen: i64,
    op: Op,
    now: i64,
) -> Result<Result<Admitted, Refusal>, Error> {
    let Some(channel) = lock_channel(facade, channel_id)? else {
        return Ok(Err(Refusal::NoGrant));
    };
    match text_of(&channel, "channelState").as_deref() {
        Some("closed") => return Ok(Err(Refusal::Closed)),
        Some("paused") => return Ok(Err(Refusal::Paused)),
        _ => {}
    }
    let version = int_of(&channel, "grantVersion").unwrap_or(0);
    let Some(grant) = grant_row(facade, channel_id, version)?.filter(|g| state(g) == "active") else {
        return Ok(Err(Refusal::NoGrant));
    };
    if millis_of(&grant, "expireDate").unwrap_or(0) <= now {
        return Ok(Err(Refusal::Expired));
    }
    if !set_of(&grant, "operations").contains(op.name()) {
        return Ok(Err(Refusal::NotPermitted));
    }
    let Some(member) = member(facade, channel_id, run_id)?.filter(|m| is_current(m, &channel)) else {
        return Ok(Err(Refusal::NotMember));
    };
    if int_of(&member, "workloadGen") != Some(workload_gen) {
        return Ok(Err(Refusal::StaleGeneration));
    }
    Ok(Ok(Admitted { channel, grant, member }))
}

/// Move the open deliveries of a channel (to one recipient, or to all) to `disposed` with `reason`. A `claimed`
/// delivery stays: its provider acceptance is not known, so it parks.
pub(crate) fn dispose_pending(
    facade: &EntityFacade,
    channel: &str,
    recipient: Option<&str>,
    reason: &str,
    now: i64,
) -> Result<usize, Error> {
    let mut find = facade
        .find(DELIVERY)?
        .eq("channelId", Value::string(channel))
        .eq("state", Value::string("pending"));
    if let Some(run) = recipient {
        find = find.eq("recipientRunId", Value::string(run));
    }
    let rows = find.for_update(true).disable_authz().list()?.into_values();
    for mut row in rows.iter().cloned() {
        row.set("state", Value::string("disposed"));
        row.set("reason", Value::string(reason));
        row.set("updatedDate", stamp(now));
        row.update(facade)?;
    }
    Ok(rows.len())
}

/// Close the open asks of a channel that match `field = run` (or all), and give back their reply reservations.
pub(crate) fn close_asks(
    facade: &EntityFacade,
    channel: &str,
    by: Option<(&str, &str)>,
    reason: &str,
) -> Result<usize, Error> {
    let mut find = facade
        .find(ASK)?
        .eq("channelId", Value::string(channel))
        .eq("state", Value::string("open"));
    if let Some((field, run)) = by {
        find = find.eq(field, Value::string(run));
    }
    let rows = find.for_update(true).disable_authz().list()?.into_values();
    for mut row in rows.iter().cloned() {
        row.set("state", Value::string("closed"));
        row.set("reason", Value::string(reason));
        row.update(facade)?;
    }
    release_reserved(facade, channel, rows.len())?;
    Ok(rows.len())
}

/// Give back `n` reply reservations on the channel's current grant.
pub(crate) fn release_reserved(facade: &EntityFacade, channel: &str, n: usize) -> Result<(), Error> {
    if n == 0 {
        return Ok(());
    }
    let Some(row) = facade
        .find(CHANNEL)?
        .eq("conversationId", Value::string(channel))
        .disable_authz()
        .one()?
    else {
        return Ok(());
    };
    let version = int_of(&row, "grantVersion").unwrap_or(0);
    if let Some(mut grant) = grant_row(facade, channel, version)? {
        let reserved = int_of(&grant, "reservedMessages").unwrap_or(0);
        let n = i64::try_from(n).unwrap_or(i64::MAX);
        grant.set("reservedMessages", Value::I64((reserved - n).max(0)));
        grant.update(facade)?;
    }
    Ok(())
}

/// The open deliveries of one recipient: the rows its inbox cap counts.
pub(crate) fn open_count(facade: &EntityFacade, recipient: &str) -> Result<usize, Error> {
    Ok(facade
        .find(DELIVERY)?
        .eq("recipientRunId", Value::string(recipient))
        .condition(Condition::is_in(
            "state",
            vec![Value::string("pending"), Value::string("claimed")],
        ))
        .condition(Condition::not_equals("intent", Value::string("reply")))
        .disable_authz()
        .list()?
        .into_values()
        .len())
}

/// A message to write on a channel.
pub(crate) struct NewMessage<'a> {
    pub channel: &'a EntityValue,
    pub from_run: &'a str,
    pub from_gen: i64,
    pub to_run: Option<&'a str>,
    pub intent: &'a str,
    pub reply_to: Option<&'a str>,
    pub tool_call_id: &'a str,
    pub input_hash: &'a str,
    pub body: &'a str,
    pub refs: serde_json::Value,
    pub now: i64,
}

/// The hash of a channel message envelope: `moqui.code.channel.v1` LF RFC 8785 JSON of channel, sequence, sender,
/// sender generation, recipient, intent, reply, body hash and file references.
fn message_hash(row: &EntityValue) -> String {
    let envelope = serde_json::json!({
        "channel": text_of(row, "conversationId"),
        "seq": int_of(row, "messageSeq"),
        "from": text_of(row, "agentRunId"),
        "fromGen": int_of(row, "senderWorkloadGen"),
        "to": text_of(row, "toRunId"),
        "intent": text_of(row, "intent"),
        "replyTo": text_of(row, "replyToMessageId"),
        "bodyHash": sha256_hex(&text_of(row, "bodyText").unwrap_or_default()),
        "refs": json_of(row, "fileRefsJson"),
    });
    sha256_hex(&format!(
        "{}\n{}",
        crate::record_sign::CHANNEL_DOMAIN,
        moqui_lib::json::canonical(&envelope)
    ))
}

/// Check a stored channel message: its envelope hash and its signature. A failed check is recorded as an audit change
/// and refuses the read.
///
/// # Errors
///
/// A database error, or a message that fails the check.
pub(crate) fn verified_message(facade: &EntityFacade, row: &EntityValue) -> Result<(), Error> {
    let id = text_of(row, "agentMessageId").unwrap_or_default();
    let hash = message_hash(row);
    let ok = text_of(row, "envelopeHash").as_deref() == Some(hash.as_str())
        && crate::record_sign::check(
            facade,
            crate::record_sign::CHANNEL_DOMAIN,
            &id,
            &hash,
            text_of(row, "signingKeyId").as_deref(),
            text_of(row, "signature").as_deref(),
        )?;
    if ok {
        return Ok(());
    }
    crate::record_sign::corrupt(facade, crate::record_sign::CHANNEL_DOMAIN, &id)?;
    Err(Error::new(format!("message {id} fails verification")))
}

/// Write the message at the channel's next sequence, with its envelope hash, and move the channel sequence on.
/// The caller holds the channel lock. Returns the message ID and sequence.
pub(crate) fn write_message(facade: &EntityFacade, m: &NewMessage<'_>) -> Result<(String, i64), Error> {
    let channel_id = text_of(m.channel, "conversationId").unwrap_or_default();
    let seq = int_of(m.channel, "lastMessageSeq").unwrap_or(0) + 1;
    let mut row = facade.make_value(MESSAGE)?;
    row.set_sequenced_id_primary(facade)?;
    row.set("conversationId", Value::string(&channel_id));
    row.set("messageSeq", Value::I64(seq));
    row.set("agentRunId", Value::string(m.from_run));
    row.set("role", Value::string("agent"));
    if let Some(to) = m.to_run {
        row.set("toRunId", Value::string(to));
    }
    row.set("intent", Value::string(m.intent));
    row.set("senderWorkloadGen", Value::I64(m.from_gen));
    if let Some(reply) = m.reply_to {
        row.set("replyToMessageId", Value::string(reply));
    }
    row.set("channelToolCallId", Value::string(m.tool_call_id));
    row.set("inputHash", Value::string(m.input_hash));
    row.set("bodyText", Value::string(m.body));
    row.set("fileRefsJson", Value::string(m.refs.to_string()));
    row.set("createdDate", stamp(m.now));
    let id = text_of(&row, "agentMessageId").unwrap_or_default();
    let hash = message_hash(&row);
    if let Some((key_id, signature)) = crate::record_sign::sign(
        facade,
        crate::record_sign::ROOM_SPEC,
        crate::record_sign::CHANNEL_DOMAIN,
        &id,
        &hash,
    )? {
        row.set("signingKeyId", Value::string(key_id));
        row.set("signature", Value::string(signature));
    }
    row.set("envelopeHash", Value::string(hash));
    row.create(facade)?;
    let mut channel = m.channel.clone();
    channel.set("lastMessageSeq", Value::I64(seq));
    channel.set("lastMessageDate", stamp(m.now));
    channel.update(facade)?;
    Ok((id, seq))
}

/// Write one pending delivery of a message.
pub(crate) fn write_delivery(
    facade: &EntityFacade,
    channel: &str,
    message: (&str, i64),
    recipient: &EntityValue,
    intent: &str,
    now: i64,
) -> Result<(), Error> {
    let mut row = facade.make_value(DELIVERY)?;
    row.set("channelId", Value::string(channel));
    row.set("messageId", Value::string(message.0));
    row.set("messageSeq", Value::I64(message.1));
    row.set(
        "recipientRunId",
        Value::string(text_of(recipient, "runId").unwrap_or_default()),
    );
    row.set("intent", Value::string(intent));
    row.set(
        "recipientGen",
        Value::I64(int_of(recipient, "workloadGen").unwrap_or(1)),
    );
    row.set("state", Value::string("pending"));
    row.set("updatedDate", stamp(now));
    row.create(facade)
}

/// Enqueue the wake of a recipient run: the run reads its intake at the next safe input boundary. The delivery row
/// holds the message, so a server with no `channel.wake` handler still delivers it there.
pub(crate) fn wake(facade: &EntityFacade, recipient: &EntityValue, payload: serde_json::Value) -> Result<(), Error> {
    crate::effect::enqueue_if_handled(
        facade,
        &crate::effect::EffectSpec {
            effect_type: "channel.wake".into(),
            conversation_id: text_of(recipient, "conversationId"),
            payload,
        },
    )
    .map(|_| ())
}

#[cfg(test)]
#[path = "tests.rs"]
mod tests;
