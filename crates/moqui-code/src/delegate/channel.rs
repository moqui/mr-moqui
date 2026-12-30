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

//! Channel operations (plan 33 §3, §4): send, ask, steer, reply, the ask outcome, inbox and status.
//!
//! Each write locks the channel, matches an exact retry by sender, tool call ID and input hash, then runs every check
//! before it writes anything: grant, recipients, limits, scope, secrets, budget and every inbox cap. So a refused
//! fan-out writes no delivery. The message, its deliveries, the ask or its reply, the budget and the wakes commit in
//! one transaction.

use std::collections::BTreeSet;

use moqui_core::entity::{EntityFacade, EntityValue};
use moqui_lib::error::Error;
use moqui_lib::object::Value;
use serde_json::json;

use super::{
    admit, is_current, lock_channel, member, members, open_count, refuse, release_reserved, set_of, sha256_hex, state,
    wake, write_delivery, write_message, Caller, Limits, NewMessage, Op, Refusal, ASK, CHANNEL, DELIVERY, FINDING,
    MAX_PAGE, MESSAGE,
};
use crate::support::{in_tx, int_of, millis_of, stamp, text_of};

/// The audit HMAC domain for withheld values. The keyed audit secret from the vault replaces it (plan 32 §5).
const AUDIT_KEY: &[u8] = b"moqui.code.channel.audit.v1";

/// The recipients of a send.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum To {
    One(String),
    /// Every other active member. The fan-out is atomic.
    All,
}

/// A server-issued file reference: a mounted root and a root-relative path.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct FileRef {
    pub root_id: String,
    pub path: String,
}

impl FileRef {
    fn to_json(refs: &[Self]) -> serde_json::Value {
        refs.iter()
            .map(|r| json!({"rootId": r.root_id, "path": r.path}))
            .collect()
    }

    pub(crate) fn from_json(value: &serde_json::Value) -> Vec<Self> {
        value
            .as_array()
            .into_iter()
            .flatten()
            .map(|r| Self {
                root_id: r["rootId"].as_str().unwrap_or_default().to_string(),
                path: r["path"].as_str().unwrap_or_default().to_string(),
            })
            .collect()
    }
}

/// A send.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Post<'a> {
    pub channel: &'a str,
    pub to: To,
    pub body: &'a str,
    pub refs: &'a [FileRef],
    /// The open ask this message answers. Only its target can reply, and only to its asker.
    pub reply_to: Option<&'a str>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Kind {
    Send,
    Steer,
    Ask { timeout_s: i64 },
}

/// Send a message. Returns the message ID.
///
/// # Errors
///
/// A database error.
pub fn send(
    facade: &EntityFacade,
    caller: &Caller,
    post: &Post<'_>,
    now: i64,
) -> Result<Result<String, Refusal>, Error> {
    write(facade, caller, post, Kind::Send, now)
}

/// Steer a child: a send with a wake intent, only along the recorded parent-child relation. The child takes it at
/// its next safe input boundary.
///
/// # Errors
///
/// A database error.
pub fn steer(
    facade: &EntityFacade,
    caller: &Caller,
    channel: &str,
    child: &str,
    text: &str,
    now: i64,
) -> Result<Result<String, Refusal>, Error> {
    let post = Post {
        channel,
        to: To::One(child.to_string()),
        body: text,
        refs: &[],
        reply_to: None,
    };
    write(facade, caller, &post, Kind::Steer, now)
}

/// Ask one member. Returns the ask ID (the ask message ID); the run waits on [`ask_outcome`]. `can_park` says the
/// driver can save and restore this tool boundary; an ask needs it.
///
/// # Errors
///
/// A database error.
#[allow(clippy::too_many_arguments)]
pub fn ask(
    facade: &EntityFacade,
    caller: &Caller,
    channel: &str,
    to: &str,
    question: &str,
    timeout_s: i64,
    can_park: bool,
    now: i64,
) -> Result<Result<String, Refusal>, Error> {
    if !can_park {
        return Ok(Err(Refusal::AskUnsupported));
    }
    let post = Post {
        channel,
        to: To::One(to.to_string()),
        body: question,
        refs: &[],
        reply_to: None,
    };
    write(facade, caller, &post, Kind::Ask { timeout_s }, now)
}

fn input_hash(op: Op, post: &Post<'_>, kind: Kind) -> String {
    let to = match &post.to {
        To::One(run) => json!(run),
        To::All => json!("*"),
    };
    let timeout = match kind {
        Kind::Ask { timeout_s } => Some(timeout_s),
        _ => None,
    };
    let input = json!({
        "op": op.name(),
        "channel": post.channel,
        "to": to,
        "body": post.body,
        "refs": FileRef::to_json(post.refs),
        "replyTo": post.reply_to,
        "timeout": timeout,
    });
    sha256_hex(&input.to_string())
}

fn subset(a: &BTreeSet<String>, b: &BTreeSet<String>) -> bool {
    a.is_subset(b)
}

/// Text may go from `sender` to `recipient` only when the sender's whole reach is inside the recipient's approved
/// input scope, and each reference names a root both have mounted.
pub(crate) fn scope_ok(sender: &EntityValue, recipient: &EntityValue, refs: &[FileRef]) -> bool {
    let sender_roots = set_of(sender, "rootIds");
    let recipient_roots = set_of(recipient, "rootIds");
    subset(&set_of(sender, "reachAcls"), &set_of(recipient, "acceptAcls"))
        && refs
            .iter()
            .all(|r| sender_roots.contains(&r.root_id) && recipient_roots.contains(&r.root_id))
}

/// The matched secret values of `text`: each word with a token shape, and each held value it holds (as is or
/// encoded).
fn findings(text: &str, held: &[String]) -> Vec<String> {
    use crate::egress::scan::holds;
    let is_sep = |c: char| c.is_whitespace() || "\"'`,;()[]{}<>".contains(c);
    let shaped: Vec<String> = text
        .split(is_sep)
        .filter(|word| !word.is_empty() && holds(word, &[]))
        .map(str::to_string)
        .collect();
    let rest: String = text.split_inclusive(is_sep).filter(|part| !holds(part, &[])).collect();
    let mut found = shaped;
    found.extend(held.iter().filter(|v| holds(&rest, std::slice::from_ref(*v))).cloned());
    found.sort();
    found.dedup();
    found
}

#[cfg(test)]
pub(crate) const fn tests_audit_key() -> &'static [u8] {
    AUDIT_KEY
}

fn hmac_hex(value: &str) -> String {
    moqui_lib::codec::hex_encode(&moqui_lib::sigv4::hmac(AUDIT_KEY, value))
}

/// Withhold a send with a secret: keep only the HMAC of each matched value, and ask for its rotation. The finding row
/// is the record; the rotation is queued only on a server with a `secret.rotate` handler.
fn withhold(facade: &EntityFacade, caller: &Caller, channel: &str, found: &[String], now: i64) -> Result<(), Error> {
    for value in found {
        let hmac = hmac_hex(value);
        let mut row = facade.make_value(FINDING)?;
        row.set_sequenced_id_primary(facade)?;
        row.set("channelId", Value::string(channel));
        row.set("senderRunId", Value::string(&caller.run_id));
        row.set("toolCallId", Value::string(&caller.tool_call_id));
        row.set("valueHmac", Value::string(&hmac));
        row.set("createdDate", stamp(now));
        row.create(facade)?;
        crate::effect::enqueue_if_handled(
            facade,
            &crate::effect::EffectSpec {
                effect_type: "secret.rotate".into(),
                conversation_id: None,
                payload: json!({"valueHmac": hmac, "source": "agentChannel", "channelId": channel}),
            },
        )?;
    }
    Ok(())
}

fn op_of(kind: Kind) -> Op {
    match kind {
        Kind::Send => Op::Send,
        Kind::Steer => Op::Steer,
        Kind::Ask { .. } => Op::Ask,
    }
}

fn open_ask(facade: &EntityFacade, asker: &str) -> Result<Option<EntityValue>, Error> {
    facade
        .find(ASK)?
        .eq("askerRunId", Value::string(asker))
        .eq("state", Value::string("open"))
        .disable_authz()
        .one()
}

#[allow(clippy::too_many_lines)]
fn write(
    facade: &EntityFacade,
    caller: &Caller,
    post: &Post<'_>,
    kind: Kind,
    now: i64,
) -> Result<Result<String, Refusal>, Error> {
    let op = op_of(kind);
    let hash = input_hash(op, post, kind);
    in_tx(facade, CHANNEL, || {
        if lock_channel(facade, post.channel)?.is_none() {
            return Ok(Err(Refusal::NoGrant));
        }
        // an exact retry returns the original ID; other input under the same key is refused
        if let Some(prior) = facade
            .find(MESSAGE)?
            .eq("conversationId", Value::string(post.channel))
            .eq("agentRunId", Value::string(&caller.run_id))
            .eq("channelToolCallId", Value::string(&caller.tool_call_id))
            .disable_authz()
            .one()?
        {
            return Ok(if text_of(&prior, "inputHash").as_deref() == Some(hash.as_str()) {
                Ok(text_of(&prior, "agentMessageId").unwrap_or_default())
            } else {
                Err(Refusal::KeyReused)
            });
        }
        let admitted = refuse!(admit(
            facade,
            post.channel,
            &caller.run_id,
            caller.workload_gen,
            op,
            now
        )?);
        let limits = Limits::of_grant(&admitted.grant);
        if post.body.len() > limits.max_text {
            return Ok(Err(Refusal::TooLong));
        }
        if post.refs.len() > limits.max_refs {
            return Ok(Err(Refusal::TooManyRefs));
        }
        let sender_roots = set_of(&admitted.member, "rootIds");
        if post.refs.iter().any(|r| !sender_roots.contains(&r.root_id)) {
            return Ok(Err(Refusal::ForeignRoot));
        }
        let recipients: Vec<EntityValue> = match &post.to {
            To::One(run) if run != &caller.run_id => member(facade, post.channel, run)?
                .filter(|m| is_current(m, &admitted.channel))
                .into_iter()
                .collect(),
            To::One(_) => Vec::new(),
            To::All => members(facade, post.channel)?
                .into_iter()
                .filter(|m| is_current(m, &admitted.channel) && text_of(m, "runId").as_deref() != Some(&caller.run_id))
                .collect(),
        };
        if recipients.is_empty() {
            return Ok(Err(Refusal::NoRecipient));
        }
        if kind == Kind::Steer {
            let child = &recipients[0];
            let parent_ok = text_of(&admitted.member, "role").as_deref() == Some("parent")
                && text_of(child, "role").as_deref() == Some("child");
            if !parent_ok {
                return Ok(Err(Refusal::NotParent));
            }
        }
        // a reply answers one open ask, from its target to its asker only
        let mut reply_ask = None;
        if let Some(ask_id) = post.reply_to {
            let Some(ask) = facade
                .find(ASK)?
                .eq("askId", Value::string(ask_id))
                .for_update(true)
                .disable_authz()
                .one()?
                .filter(|a| text_of(a, "channelId").as_deref() == Some(post.channel))
            else {
                return Ok(Err(Refusal::NoAsk));
            };
            let asker = text_of(&ask, "askerRunId").unwrap_or_default();
            if matches!(post.to, To::All) {
                return Ok(Err(Refusal::BroadcastReply));
            }
            if state(&ask) != "open" || millis_of(&ask, "deadlineDate").unwrap_or(0) <= now {
                return Ok(Err(Refusal::AskClosed));
            }
            if text_of(&ask, "targetRunId").as_deref() != Some(caller.run_id.as_str()) || post.to != To::One(asker) {
                return Ok(Err(Refusal::ReplyMismatch));
            }
            reply_ask = Some(ask);
        }
        if let Kind::Ask { .. } = kind {
            if recipients.len() != 1 {
                return Ok(Err(Refusal::AskNeedsOne));
            }
            if open_ask(facade, &caller.run_id)?.is_some() {
                return Ok(Err(Refusal::AskOpen));
            }
            let target = text_of(&recipients[0], "runId").unwrap_or_default();
            if open_ask(facade, &target)?.is_some() {
                return Ok(Err(Refusal::RecipientWaiting));
            }
        }
        if recipients.iter().any(|r| !scope_ok(&admitted.member, r, post.refs)) {
            return Ok(Err(Refusal::ScopeMismatch));
        }
        let found = findings(post.body, &caller.held);
        if !found.is_empty() {
            withhold(facade, caller, post.channel, &found, now)?;
            return Ok(Err(Refusal::SecretWithheld));
        }
        let mut grant = admitted.grant.clone();
        let used = int_of(&grant, "usedMessages").unwrap_or(0);
        let reserved = int_of(&grant, "reservedMessages").unwrap_or(0);
        let need = match (kind, &reply_ask) {
            (_, Some(_)) => 0,
            (Kind::Ask { .. }, None) => 2,
            _ => 1,
        };
        if used + reserved + need > limits.messages {
            return Ok(Err(Refusal::BudgetSpent));
        }
        if reply_ask.is_none() {
            for r in &recipients {
                if open_count(facade, &text_of(r, "runId").unwrap_or_default())? >= limits.inbox_cap {
                    return Ok(Err(Refusal::InboxFull));
                }
            }
        }
        // every check passed: write it all
        let intent = match (kind, &reply_ask) {
            (_, Some(_)) => "reply",
            (Kind::Send, None) => "inform",
            (Kind::Steer | Kind::Ask { .. }, None) => "wake",
        };
        let to_run = match &post.to {
            To::One(run) => Some(run.as_str()),
            To::All => None,
        };
        let (message_id, seq) = write_message(
            facade,
            &NewMessage {
                channel: &admitted.channel,
                from_run: &caller.run_id,
                from_gen: caller.workload_gen,
                to_run,
                intent,
                reply_to: post.reply_to,
                tool_call_id: &caller.tool_call_id,
                input_hash: &hash,
                body: post.body,
                refs: FileRef::to_json(post.refs),
                now,
            },
        )?;
        for r in &recipients {
            write_delivery(facade, post.channel, (&message_id, seq), r, intent, now)?;
        }
        match (kind, reply_ask) {
            (_, Some(mut ask)) => {
                ask.set("state", Value::string("replied"));
                ask.set("replyMessageId", Value::string(&message_id));
                ask.update(facade)?;
                grant.set("reservedMessages", Value::I64((reserved - 1).max(0)));
                grant.set("usedMessages", Value::I64(used + 1));
                let asker = &recipients[0];
                wake(
                    facade,
                    asker,
                    json!({"channelId": post.channel, "askId": text_of(&ask, "askId"), "reply": true}),
                )?;
            }
            (Kind::Ask { timeout_s }, None) => {
                let remaining = (millis_of(&grant, "expireDate").unwrap_or(now) - now) / 1000;
                let secs = timeout_s.clamp(1, limits.max_ask_s).min(remaining.max(1));
                let mut row = facade.make_value(ASK)?;
                row.set("askId", Value::string(&message_id));
                row.set("channelId", Value::string(post.channel));
                row.set("askerRunId", Value::string(&caller.run_id));
                row.set(
                    "targetRunId",
                    Value::string(text_of(&recipients[0], "runId").unwrap_or_default()),
                );
                row.set("deadlineDate", stamp(now + secs * 1000));
                row.set("state", Value::string("open"));
                row.set("consumed", Value::string("N"));
                row.create(facade)?;
                grant.set("usedMessages", Value::I64(used + 1));
                grant.set("reservedMessages", Value::I64(reserved + 1));
            }
            _ => grant.set("usedMessages", Value::I64(used + 1)),
        }
        grant.update(facade)?;
        if intent == "wake" {
            for r in &recipients {
                wake(facade, r, json!({"channelId": post.channel, "messageId": message_id}))?;
            }
        }
        crate::change::append(
            facade,
            &crate::change::ChangeSpec {
                change_type: "channel.message".into(),
                conversation_id: Some(post.channel.to_string()),
                project_id: None,
                user_id: text_of(&admitted.channel, "userId"),
                payload: json!({
                    "channelId": post.channel,
                    "messageId": message_id,
                    "seq": seq,
                    "fromRunId": caller.run_id,
                    "recipients": recipients.iter().map(|r| text_of(r, "runId")).collect::<Vec<_>>(),
                }),
            },
        )?;
        Ok(Ok(message_id))
    })
}

/// The outcome of an ask, as its asker reads it.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum AskOutcome {
    Waiting {
        deadline_ms: i64,
    },
    Reply {
        message_id: String,
        body: String,
    },
    Timeout,
    Closed(String),
    /// The reply came, but the asker may no longer read its source.
    Restricted,
    /// The reply was already returned once.
    Consumed,
}

/// Read or settle an ask's outcome under the channel lock with server time. A wake or job timer only calls this:
/// it cannot return a timeout before the deadline, and a reply committed before the deadline wins over a late wake.
/// The reply returns once.
///
/// # Errors
///
/// A database error.
pub fn ask_outcome(
    facade: &EntityFacade,
    asker: &str,
    ask_id: &str,
    now: i64,
) -> Result<Result<AskOutcome, Refusal>, Error> {
    in_tx(facade, CHANNEL, || {
        let Some(peek) = facade
            .find(ASK)?
            .eq("askId", Value::string(ask_id))
            .disable_authz()
            .one()?
        else {
            return Ok(Err(Refusal::NoAsk));
        };
        let channel_id = text_of(&peek, "channelId").unwrap_or_default();
        lock_channel(facade, &channel_id)?;
        let Some(mut ask) = facade
            .find(ASK)?
            .eq("askId", Value::string(ask_id))
            .for_update(true)
            .disable_authz()
            .one()?
        else {
            return Ok(Err(Refusal::NoAsk));
        };
        if text_of(&ask, "askerRunId").as_deref() != Some(asker) {
            return Ok(Err(Refusal::NotAsker));
        }
        let outcome = match state(&ask).as_str() {
            "replied" if text_of(&ask, "consumed").as_deref() == Some("Y") => AskOutcome::Consumed,
            "replied" => {
                let reply_id = text_of(&ask, "replyMessageId").unwrap_or_default();
                ask.set("consumed", Value::string("Y"));
                ask.update(facade)?;
                let target = text_of(&ask, "targetRunId").unwrap_or_default();
                let (me, them) = (
                    member(facade, &channel_id, asker)?,
                    member(facade, &channel_id, &target)?,
                );
                let readable =
                    matches!((&me, &them), (Some(me), Some(them)) if state(me) == "active" && scope_ok(them, me, &[]));
                let delivery_state = if readable { "delivered" } else { "restricted" };
                if let Some(mut d) = facade
                    .find(DELIVERY)?
                    .eq("channelId", Value::string(&channel_id))
                    .eq("messageId", Value::string(&reply_id))
                    .eq("recipientRunId", Value::string(asker))
                    .disable_authz()
                    .one()?
                {
                    d.set("state", Value::string(delivery_state));
                    d.set("updatedDate", stamp(now));
                    d.update(facade)?;
                }
                if readable {
                    let reply = facade
                        .find(MESSAGE)?
                        .eq("agentMessageId", Value::string(&reply_id))
                        .disable_authz()
                        .one()?;
                    if let Some(m) = &reply {
                        super::verified_message(facade, m)?;
                    }
                    let body = reply.and_then(|m| text_of(&m, "bodyText")).unwrap_or_default();
                    AskOutcome::Reply {
                        message_id: reply_id,
                        body,
                    }
                } else {
                    AskOutcome::Restricted
                }
            }
            "open" => {
                let deadline = millis_of(&ask, "deadlineDate").unwrap_or(0);
                if now >= deadline {
                    ask.set("state", Value::string("timeout"));
                    ask.update(facade)?;
                    release_reserved(facade, &channel_id, 1)?;
                    AskOutcome::Timeout
                } else {
                    AskOutcome::Waiting { deadline_ms: deadline }
                }
            }
            "timeout" => AskOutcome::Timeout,
            _ => AskOutcome::Closed(text_of(&ask, "reason").unwrap_or_default()),
        };
        Ok(Ok(outcome))
    })
}

/// One inbox row: IDs and states only. Bodies reach the model only through intake.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct InboxRow {
    pub message_id: String,
    pub seq: i64,
    pub intent: String,
    pub state: String,
    pub reason: Option<String>,
}

/// A bounded page of the caller's deliveries on a channel after `after_seq`.
///
/// # Errors
///
/// A database error.
pub fn inbox(
    facade: &EntityFacade,
    caller: &Caller,
    channel: &str,
    after_seq: i64,
    limit: usize,
    now: i64,
) -> Result<Result<Vec<InboxRow>, Refusal>, Error> {
    in_tx(facade, CHANNEL, || {
        refuse!(admit(
            facade,
            channel,
            &caller.run_id,
            caller.workload_gen,
            Op::Inbox,
            now
        )?);
        let rows = facade
            .find(DELIVERY)?
            .eq("channelId", Value::string(channel))
            .eq("recipientRunId", Value::string(&caller.run_id))
            .condition(moqui_db::sql::Condition::greater("messageSeq", Value::I64(after_seq)))
            .order_by("messageSeq", false)
            .limit(limit.clamp(1, MAX_PAGE) as i64)
            .disable_authz()
            .list()?
            .into_values();
        Ok(Ok(rows
            .iter()
            .map(|d| InboxRow {
                message_id: text_of(d, "messageId").unwrap_or_default(),
                seq: int_of(d, "messageSeq").unwrap_or(0),
                intent: text_of(d, "intent").unwrap_or_default(),
                state: state(d),
                reason: text_of(d, "reason"),
            })
            .collect()))
    })
}

/// The typed status of a member. No free text: role, state, input cursor and whether it waits on an ask.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct MemberStatus {
    pub run_id: String,
    pub role: String,
    pub state: String,
    pub input_cursor: i64,
    pub waiting: bool,
}

/// The status of one member, for a caller the grant allows to read it.
///
/// # Errors
///
/// A database error.
pub fn status(
    facade: &EntityFacade,
    caller: &Caller,
    channel: &str,
    of: &str,
    now: i64,
) -> Result<Result<MemberStatus, Refusal>, Error> {
    in_tx(facade, CHANNEL, || {
        refuse!(admit(
            facade,
            channel,
            &caller.run_id,
            caller.workload_gen,
            Op::Status,
            now
        )?);
        let Some(m) = member(facade, channel, of)? else {
            return Ok(Err(Refusal::NoRecipient));
        };
        Ok(Ok(MemberStatus {
            run_id: of.to_string(),
            role: text_of(&m, "role").unwrap_or_default(),
            state: state(&m),
            input_cursor: int_of(&m, "inputCursor").unwrap_or(0),
            waiting: open_ask(facade, of)?.is_some(),
        }))
    })
}
