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

//! Channel grants and lifecycle (plan 33 §2). An agent can propose; only the channel owner commits from the user
//! interface. The commit binds the exact grant hash and one command receipt, so a replayed or edited decision fails.

use moqui_core::entity::EntityFacade;
use moqui_lib::error::Error;
use moqui_lib::object::Value;
use serde_json::json;

use super::{
    close_asks, dispose_pending, grant_row, is_current, join, lock_channel, member, members, refuse, set_of,
    sha256_hex, state, Limits, Op, Refusal, CHANNEL, GRANT, KIND, MEMBER,
};
use crate::support::{in_tx, int_of, millis_of, stamp, text_of};

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Shape {
    ParentChild,
    Peers,
    Pair,
}

impl Shape {
    #[must_use]
    pub const fn name(self) -> &'static str {
        match self {
            Self::ParentChild => "parent-child",
            Self::Peers => "peers",
            Self::Pair => "pair",
        }
    }

    fn parse(name: &str) -> Option<Self> {
        [Self::ParentChild, Self::Peers, Self::Pair]
            .into_iter()
            .find(|s| s.name() == name)
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Role {
    Parent,
    Child,
    Peer,
}

impl Role {
    #[must_use]
    pub const fn name(self) -> &'static str {
        match self {
            Self::Parent => "parent",
            Self::Child => "child",
            Self::Peer => "peer",
        }
    }
}

/// One requested member. `reach` is the run's whole reachable data scope (mounts, retained context, tool routes,
/// acquired ACLs and prior deliveries); `accepts` is its approved input scope; `roots` are its mounted roots.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct MemberSpec {
    pub run_id: String,
    pub conversation_id: String,
    pub role: Role,
    pub reach: Vec<String>,
    pub accepts: Vec<String>,
    pub roots: Vec<String>,
}

/// What the user control shows: members, operations, expiry and limits.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Proposal {
    pub members: Vec<MemberSpec>,
    pub operations: Vec<Op>,
    pub expire_ms: i64,
    pub limits: Limits,
    /// For a child pending launch: the exact task launch receipt.
    pub launch_receipt: Option<String>,
}

/// Who acts, as the server authenticated it.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Principal {
    /// The authenticated user interface (a browser or app session).
    UserInterface { user_id: String },
    /// A user API key: it can propose and control, never commit a grant.
    ApiKey { user_id: String },
    /// An agent run.
    Run { run_id: String },
}

impl Principal {
    fn holder(&self) -> String {
        match self {
            Self::UserInterface { user_id } | Self::ApiKey { user_id } => format!("user:{user_id}"),
            Self::Run { run_id } => format!("run:{run_id}"),
        }
    }

    fn user(&self) -> Option<&str> {
        match self {
            Self::UserInterface { user_id } | Self::ApiKey { user_id } => Some(user_id),
            Self::Run { .. } => None,
        }
    }
}

/// Open a channel for `owner`, with messaging off (no grant).
///
/// # Errors
///
/// A database error.
pub fn create(facade: &EntityFacade, owner: &str, shape: Shape, now: i64) -> Result<String, Error> {
    in_tx(facade, CHANNEL, || {
        let mut row = facade.make_value(CHANNEL)?;
        row.set_sequenced_id_primary(facade)?;
        row.set("userId", Value::string(owner));
        row.set("conversationKind", Value::string(KIND));
        row.set("channelShape", Value::string(shape.name()));
        row.set("channelState", Value::string("open"));
        row.set("ownerEpoch", Value::I64(1));
        row.set("grantVersion", Value::I64(0));
        row.set("lastMessageSeq", Value::I64(0));
        row.set("title", Value::string("Agent channel"));
        row.set("createdDate", stamp(now));
        row.create(facade)?;
        Ok(text_of(&row, "conversationId").unwrap_or_default())
    })
}

fn sorted(items: &[String]) -> Vec<String> {
    let mut items = items.to_vec();
    items.sort();
    items.dedup();
    items
}

fn canonical(channel: &str, version: i64, p: &Proposal) -> serde_json::Value {
    let mut members: Vec<&MemberSpec> = p.members.iter().collect();
    members.sort_by(|a, b| a.run_id.cmp(&b.run_id));
    let mut ops: Vec<&str> = p.operations.iter().map(|op| op.name()).collect();
    ops.sort_unstable();
    ops.dedup();
    json!({
        "channel": channel,
        "version": version,
        "members": members.iter().map(|m| json!({
            "runId": m.run_id,
            "conversationId": m.conversation_id,
            "role": m.role.name(),
            "reach": sorted(&m.reach),
            "accepts": sorted(&m.accepts),
            "roots": sorted(&m.roots),
        })).collect::<Vec<_>>(),
        "operations": ops,
        "expireMs": p.expire_ms,
        "limits": p.limits.capped().to_json(),
        "launchReceipt": p.launch_receipt,
    })
}

fn check_shape(shape: Shape, p: &Proposal) -> Result<(), Refusal> {
    let mut runs: Vec<&str> = p.members.iter().map(|m| m.run_id.as_str()).collect();
    runs.sort_unstable();
    runs.dedup();
    if runs.len() != p.members.len() || runs.len() < 2 {
        return Err(Refusal::BadGrant("members"));
    }
    if p.operations.is_empty() {
        return Err(Refusal::BadGrant("operations"));
    }
    let parents = p.members.iter().filter(|m| m.role == Role::Parent).count();
    let peers = p.members.iter().filter(|m| m.role == Role::Peer).count();
    let ok = match shape {
        Shape::ParentChild => parents == 1 && peers == 0,
        Shape::Peers => peers == p.members.len(),
        Shape::Pair => p.members.len() == 2 && (peers == 2 || (parents == 1 && peers == 0)),
    };
    if !ok {
        return Err(Refusal::BadGrant("shape"));
    }
    if p.operations.contains(&Op::Steer) && parents == 0 {
        return Err(Refusal::BadGrant("steer"));
    }
    Ok(())
}

/// Store a proposed grant version. An agent may call this; it grants nothing.
///
/// # Errors
///
/// A database error.
pub fn propose(
    facade: &EntityFacade,
    channel_id: &str,
    proposal: &Proposal,
    by: &Principal,
    now: i64,
) -> Result<Result<(i64, String), Refusal>, Error> {
    in_tx(facade, CHANNEL, || {
        let Some(channel) = lock_channel(facade, channel_id)? else {
            return Ok(Err(Refusal::NoChannel));
        };
        if text_of(&channel, "channelState").as_deref() == Some("closed") {
            return Ok(Err(Refusal::Closed));
        }
        let shape = text_of(&channel, "channelShape")
            .as_deref()
            .and_then(Shape::parse)
            .unwrap_or(Shape::Peers);
        refuse!(check_shape(shape, proposal));
        if proposal.expire_ms <= now {
            return Ok(Err(Refusal::Expired));
        }
        let last = facade
            .find(GRANT)?
            .eq("channelId", Value::string(channel_id))
            .order_by("grantVersion", true)
            .limit(1)
            .disable_authz()
            .one()?;
        let version = last.and_then(|g| int_of(&g, "grantVersion")).unwrap_or(0) + 1;
        let body = canonical(channel_id, version, proposal);
        let hash = sha256_hex(&format!("moqui.code.channel.grant.v1\n{body}"));
        let limits = proposal.limits.capped();
        let ops: Vec<String> = proposal.operations.iter().map(|op| op.name().to_string()).collect();
        let mut row = facade.make_value(GRANT)?;
        row.set("channelId", Value::string(channel_id));
        row.set("grantVersion", Value::I64(version));
        row.set("grantHash", Value::string(&hash));
        row.set("grantJson", Value::string(body.to_string()));
        row.set("state", Value::string("proposed"));
        row.set("proposedBy", Value::string(by.holder()));
        if let Some(receipt) = &proposal.launch_receipt {
            row.set("launchReceiptId", Value::string(receipt));
        }
        row.set("expireDate", stamp(proposal.expire_ms));
        row.set("operations", Value::string(join(&ops)));
        row.set("messageBudget", Value::I64(limits.messages));
        row.set("usedMessages", Value::I64(0));
        row.set("reservedMessages", Value::I64(0));
        row.set("createdDate", stamp(now));
        row.create(facade)?;
        Ok(Ok((version, hash)))
    })
}

/// The user's decision on one proposed version.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Decision<'a> {
    pub channel_id: &'a str,
    pub version: i64,
    pub grant_hash: &'a str,
    /// The command receipt of the user interface action. One receipt commits one grant.
    pub receipt_id: &'a str,
}

/// Commit a proposed grant. Only the channel owner from the user interface can. The exact retry of the same decision
/// returns `Ok`. The members of the new version replace the old: a member not in it is removed.
///
/// # Errors
///
/// A database error.
pub fn commit(facade: &EntityFacade, d: &Decision<'_>, by: &Principal, now: i64) -> Result<Result<(), Refusal>, Error> {
    let Principal::UserInterface { user_id } = by else {
        return Ok(Err(Refusal::UserOnly));
    };
    in_tx(facade, CHANNEL, || {
        let Some(mut channel) = lock_channel(facade, d.channel_id)? else {
            return Ok(Err(Refusal::NoChannel));
        };
        if text_of(&channel, "userId").as_deref() != Some(user_id.as_str()) {
            return Ok(Err(Refusal::UserOnly));
        }
        if text_of(&channel, "channelState").as_deref() == Some("closed") {
            return Ok(Err(Refusal::Closed));
        }
        let Some(mut grant) = grant_row(facade, d.channel_id, d.version)? else {
            return Ok(Err(Refusal::NoGrant));
        };
        let receipt = text_of(&grant, "decisionReceiptId");
        match state(&grant).as_str() {
            "active"
                if receipt.as_deref() == Some(d.receipt_id)
                    && text_of(&grant, "grantHash").as_deref() == Some(d.grant_hash) =>
            {
                return Ok(Ok(()));
            }
            "proposed" => {}
            _ => return Ok(Err(Refusal::StaleDecision)),
        }
        if text_of(&grant, "grantHash").as_deref() != Some(d.grant_hash) {
            return Ok(Err(Refusal::GrantMismatch));
        }
        let used = facade
            .find(GRANT)?
            .eq("decisionReceiptId", Value::string(d.receipt_id))
            .disable_authz()
            .list()?
            .into_values();
        if !used.is_empty() {
            return Ok(Err(Refusal::ReceiptUsed));
        }
        if millis_of(&grant, "expireDate").unwrap_or(0) <= now {
            return Ok(Err(Refusal::Expired));
        }
        // the old versions stop granting
        let others = facade
            .find(GRANT)?
            .eq("channelId", Value::string(d.channel_id))
            .disable_authz()
            .list()?
            .into_values();
        for mut other in others {
            let s = state(&other);
            if int_of(&other, "grantVersion") != Some(d.version) && (s == "active" || s == "proposed") {
                other.set("state", Value::string("superseded"));
                other.update(facade)?;
            }
        }
        grant.set("state", Value::string("active"));
        grant.set("decisionReceiptId", Value::string(d.receipt_id));
        grant.set("decidedByUserId", Value::string(user_id));
        grant.set("decidedDate", stamp(now));
        grant.update(facade)?;
        let body: serde_json::Value =
            serde_json::from_str(&text_of(&grant, "grantJson").unwrap_or_default()).unwrap_or_default();
        let mut granted = Vec::new();
        for m in body["members"].as_array().into_iter().flatten() {
            let run = m["runId"].as_str().unwrap_or_default().to_string();
            let list = |key: &str| -> Vec<String> {
                m[key]
                    .as_array()
                    .into_iter()
                    .flatten()
                    .filter_map(|v| v.as_str().map(str::to_string))
                    .collect()
            };
            let (mut row, new) = match member(facade, d.channel_id, &run)? {
                Some(row) => (row, false),
                None => {
                    let mut row = facade.make_value(MEMBER)?;
                    row.set("channelId", Value::string(d.channel_id));
                    row.set("runId", Value::string(&run));
                    row.set("workloadGen", Value::I64(1));
                    row.set("inputCursor", Value::I64(0));
                    (row, true)
                }
            };
            if new || state(&row) != "finished" {
                row.set("state", Value::string("active"));
            }
            row.set(
                "conversationId",
                Value::string(m["conversationId"].as_str().unwrap_or_default()),
            );
            row.set("role", Value::string(m["role"].as_str().unwrap_or("peer")));
            row.set("grantVersion", Value::I64(d.version));
            row.set("reachAcls", Value::string(join(&list("reach"))));
            row.set("acceptAcls", Value::string(join(&list("accepts"))));
            row.set("rootIds", Value::string(join(&list("roots"))));
            if new {
                row.create(facade)?;
            } else {
                row.update(facade)?;
            }
            granted.push(run);
        }
        for mut row in members(facade, d.channel_id)? {
            let run = text_of(&row, "runId").unwrap_or_default();
            if !granted.contains(&run) && state(&row) == "active" {
                row.set("state", Value::string("removed"));
                row.update(facade)?;
                dispose_pending(facade, d.channel_id, Some(&run), "member_removed", now)?;
                close_asks(facade, d.channel_id, Some(("targetRunId", &run)), "member_removed")?;
                close_asks(facade, d.channel_id, Some(("askerRunId", &run)), "member_removed")?;
                super::claim::release_run(facade, d.channel_id, &run)?;
            }
        }
        channel.set("grantVersion", Value::I64(d.version));
        channel.update(facade)?;
        crate::change::append(
            facade,
            &crate::change::ChangeSpec {
                change_type: "channel.granted".into(),
                conversation_id: Some(d.channel_id.to_string()),
                project_id: None,
                user_id: Some(user_id.clone()),
                payload: json!({"channelId": d.channel_id, "grantVersion": d.version}),
            },
        )?;
        Ok(Ok(()))
    })
}

/// A control action of the grant owner.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Control {
    Pause,
    Resume,
    Close,
}

/// Pause, resume or close a channel. Only the owner (from the interface or an API key) can. A pause blocks new sends
/// and intake; deadlines continue. A close disposes unsent deliveries, closes open asks and releases claims.
///
/// # Errors
///
/// A database error.
pub fn control(
    facade: &EntityFacade,
    channel_id: &str,
    action: Control,
    by: &Principal,
    now: i64,
) -> Result<Result<(), Refusal>, Error> {
    let Some(user) = by.user() else {
        return Ok(Err(Refusal::UserOnly));
    };
    in_tx(facade, CHANNEL, || {
        let Some(channel) = lock_channel(facade, channel_id)? else {
            return Ok(Err(Refusal::NoChannel));
        };
        if text_of(&channel, "userId").as_deref() != Some(user) {
            return Ok(Err(Refusal::UserOnly));
        }
        match (text_of(&channel, "channelState").as_deref(), action) {
            (Some("closed"), _) => Ok(Err(Refusal::Closed)),
            (_, Control::Close) => {
                close_out(facade, channel, "channel_closed", now)?;
                Ok(Ok(()))
            }
            (_, Control::Pause | Control::Resume) => {
                let mut channel = channel;
                let to = if action == Control::Pause { "paused" } else { "open" };
                channel.set("channelState", Value::string(to));
                channel.update(facade)?;
                Ok(Ok(()))
            }
        }
    })
}

fn close_out(
    facade: &EntityFacade,
    mut channel: moqui_core::entity::EntityValue,
    reason: &str,
    now: i64,
) -> Result<(), Error> {
    let id = text_of(&channel, "conversationId").unwrap_or_default();
    dispose_pending(facade, &id, None, reason, now)?;
    close_asks(facade, &id, None, reason)?;
    for row in facade
        .find(super::CLAIM)?
        .eq("channelId", Value::string(&id))
        .disable_authz()
        .list()?
        .into_values()
    {
        row.delete(facade)?;
    }
    let version = int_of(&channel, "grantVersion").unwrap_or(0);
    if let Some(mut grant) = grant_row(facade, &id, version)? {
        grant.set("state", Value::string("closed"));
        grant.update(facade)?;
    }
    channel.set("channelState", Value::string("closed"));
    channel.update(facade)
}

/// Close a channel whose grant has expired. Returns whether it closed it.
///
/// # Errors
///
/// A database error.
pub fn expire(facade: &EntityFacade, channel_id: &str, now: i64) -> Result<bool, Error> {
    in_tx(facade, CHANNEL, || {
        let Some(channel) = lock_channel(facade, channel_id)? else {
            return Ok(false);
        };
        if text_of(&channel, "channelState").as_deref() == Some("closed") {
            return Ok(false);
        }
        let version = int_of(&channel, "grantVersion").unwrap_or(0);
        let expired = grant_row(facade, channel_id, version)?
            .is_some_and(|g| state(&g) == "active" && millis_of(&g, "expireDate").unwrap_or(0) <= now);
        if expired {
            close_out(facade, channel, "expired", now)?;
        }
        Ok(expired)
    })
}

/// A member run ended: remove it from new sends, dispose what waits for it, close its asks and release its claims.
///
/// # Errors
///
/// A database error.
pub fn finish_member(facade: &EntityFacade, channel_id: &str, run_id: &str, now: i64) -> Result<(), Error> {
    in_tx(facade, CHANNEL, || {
        if lock_channel(facade, channel_id)?.is_none() {
            return Ok(());
        }
        let Some(mut row) = member(facade, channel_id, run_id)? else {
            return Ok(());
        };
        row.set("state", Value::string("finished"));
        row.update(facade)?;
        dispose_pending(facade, channel_id, Some(run_id), "recipient_finished", now)?;
        close_asks(facade, channel_id, Some(("targetRunId", run_id)), "recipient_finished")?;
        close_asks(facade, channel_id, Some(("askerRunId", run_id)), "asker_finished")?;
        super::claim::release_run(facade, channel_id, run_id)
    })
}

/// A new logical workload attempt replaced the run's workload (not an executor takeover, which keeps it). Unclaimed
/// inputs for the old generation dispose as superseded when they reach the head. Returns the new generation.
///
/// # Errors
///
/// A database error.
pub fn replace_workload(facade: &EntityFacade, run_id: &str) -> Result<i64, Error> {
    in_tx(facade, MEMBER, || {
        let rows = facade
            .find(MEMBER)?
            .eq("runId", Value::string(run_id))
            .for_update(true)
            .disable_authz()
            .list()?
            .into_values();
        let mut newest = 0;
        for mut row in rows {
            let next = int_of(&row, "workloadGen").unwrap_or(1) + 1;
            row.set("workloadGen", Value::I64(next));
            row.update(facade)?;
            newest = newest.max(next);
        }
        Ok(newest)
    })
}

/// Change a member's scope. The channel lock orders the change against every admission and intake.
///
/// # Errors
///
/// A database error.
pub fn set_scope(
    facade: &EntityFacade,
    channel_id: &str,
    run_id: &str,
    reach: &[String],
    accepts: &[String],
    roots: &[String],
) -> Result<(), Error> {
    in_tx(facade, CHANNEL, || {
        if lock_channel(facade, channel_id)?.is_none() {
            return Ok(());
        }
        if let Some(mut row) = member(facade, channel_id, run_id)? {
            row.set("reachAcls", Value::string(join(reach)));
            row.set("acceptAcls", Value::string(join(accepts)));
            row.set("rootIds", Value::string(join(roots)));
            row.update(facade)?;
        }
        Ok(())
    })
}

/// The tools the gateway publishes to a run: the operations of its live grants. A run with no live grant gets none.
/// Steer needs the parent role.
///
/// # Errors
///
/// A database error.
pub fn tools(facade: &EntityFacade, run_id: &str, now: i64) -> Result<Vec<&'static str>, Error> {
    let rows = facade
        .find(MEMBER)?
        .eq("runId", Value::string(run_id))
        .eq("state", Value::string("active"))
        .disable_authz()
        .list()?
        .into_values();
    let mut ops = std::collections::BTreeSet::new();
    for m in rows {
        let channel_id = text_of(&m, "channelId").unwrap_or_default();
        let Some(channel) = facade
            .find(CHANNEL)?
            .eq("conversationId", Value::string(&channel_id))
            .disable_authz()
            .one()?
        else {
            continue;
        };
        if text_of(&channel, "channelState").as_deref() != Some("open") || !is_current(&m, &channel) {
            continue;
        }
        let version = int_of(&channel, "grantVersion").unwrap_or(0);
        let Some(grant) = facade
            .find(GRANT)?
            .eq("channelId", Value::string(&channel_id))
            .eq("grantVersion", Value::I64(version))
            .disable_authz()
            .one()?
        else {
            continue;
        };
        if state(&grant) != "active" || millis_of(&grant, "expireDate").unwrap_or(0) <= now {
            continue;
        }
        let parent = text_of(&m, "role").as_deref() == Some("parent");
        for name in set_of(&grant, "operations") {
            if let Some(op) = Op::parse(&name) {
                if op != Op::Steer || parent {
                    ops.insert(op);
                }
            }
        }
    }
    Ok(ops.into_iter().map(Op::name).collect())
}
