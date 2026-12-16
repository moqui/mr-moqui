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

//! The cluster leases of the adapters that hold a connection of their own (GroupMe's push channel, a mesh radio): one
//! node of a cluster holds each bridge's connection, by a row of `moqui.server.NamedLock` scope `EdgeSender` named
//! `<prefix>:<bridge>` (the replication sender's and the SIP trunks' lock table), claimed and renewed by the node's
//! coordinator in one pass for all its bridges, and taken over by another node once its lease lapses (by the
//! database's clock).

use std::collections::{HashMap, HashSet};
use std::time::Duration;

use moqui_core::cluster::conditional::{update_where, Commit};
use moqui_core::cluster::lock::{self, Name, ENTITY};
use moqui_core::entity::{Condition, EntityFacade};
use moqui_core::user::{stamp_value, value_millis};
use moqui_lib::error::Error as LibError;
use moqui_lib::object::Value;

const SCOPE: &str = "EdgeSender";

/// A coordinator keeps only capabilities acquired by its own batch claims. The member
/// includes its incarnation so a retiring coordinator cannot free its successor's rows.
#[derive(Default)]
struct Claims(HashMap<(String, String), HashMap<String, String>>);

fn in_set(field: &str, values: impl Iterator<Item = String>) -> Condition {
    Condition::is_in(field, values.map(Value::string).collect())
}

fn owned(member: &str, grants: &HashMap<String, String>) -> Condition {
    let tokens: HashSet<_> = grants.values().cloned().collect();
    Condition::and(vec![
        Condition::equals("lockScope", Value::string(SCOPE)),
        Condition::equals("leaseOwner", Value::string(member)),
        in_set("lockKey", grants.keys().cloned()),
        in_set("leaseToken", tokens.into_iter()),
    ])
}

/// The lock row of bridge `bridge_id`'s connection: `<prefix>:<bridge>`.
pub fn lock_name(prefix: &str, bridge_id: &str) -> String {
    format!("{prefix}:{bridge_id}")
}

/// Claim or renew, for `member`, the connections of `bridge_ids` in one pass: renew those it holds, take those free
/// or lapsed (by the database's clock) up to `node_max` in all. The bridges it holds now.
///
/// # Errors
///
/// When the lock rows cannot be read or written.
pub fn claim_all(
    facade: &EntityFacade,
    prefix: &str,
    bridge_ids: &[String],
    member: &str,
    node_max: usize,
    lease: Duration,
) -> Result<HashSet<String>, LibError> {
    if bridge_ids.is_empty() {
        return Ok(HashSet::new());
    }
    let names: Vec<String> = bridge_ids.iter().map(|id| lock_name(prefix, id)).collect();
    let coordinator = (prefix.to_string(), member.to_string());
    let mut grants = facade.with_slot_read(Claims::default, |claims| {
        claims.0.get(&coordinator).cloned().unwrap_or_default()
    });
    let now = moqui_core::cluster::db_now(facade);
    let until = now.saturating_add(i64::try_from(lease.as_millis()).unwrap_or(i64::MAX));
    let read = || {
        facade
            .find(ENTITY)?
            .eq("lockScope", Value::string(SCOPE))
            .condition(in_set("lockKey", names.iter().cloned()))
            .use_cache(false)
            .disable_authz()
            .list()
    };
    let rows = read()?;
    let mut seen = HashSet::new();
    let mut mine = HashMap::new();
    let mut free = Vec::new();
    for row in rows.values() {
        let Some(key) = row.get("lockKey").and_then(Value::as_str) else {
            continue;
        };
        seen.insert(key);
        let live = row
            .get("leaseExpireDate")
            .and_then(value_millis)
            .is_some_and(|date| date > now);
        let token = row.get("leaseToken").and_then(Value::as_str);
        if token.is_none() || !live {
            free.push(key.to_string());
        } else if let Some(token) = token.filter(|token| {
            grants
                .get(key)
                .is_some_and(|grant| moqui_lib::codec::constant_time_eq(grant.as_bytes(), token.as_bytes()))
        }) {
            mine.insert(key.to_string(), token.to_string());
        }
    }
    if !mine.is_empty() {
        let condition = Condition::and(vec![
            owned(member, &mine),
            Condition::greater("leaseExpireDate", stamp_value(now)),
        ]);
        update_where(
            facade,
            ENTITY,
            &[("leaseExpireDate", stamp_value(until))],
            &condition,
            Commit::Own,
        )?;
    }
    let room = node_max.saturating_sub(mine.len());
    for name in names
        .iter()
        .filter(|name| !seen.contains(name.as_str()))
        .take(room.saturating_sub(free.len()))
    {
        Name::new(SCOPE, name).ensure(facade, now)?;
        free.push(name.clone());
    }
    free.truncate(room);
    if !free.is_empty() {
        // All rows acquired by this statement share one fresh batch capability.
        let token = lock::token()?;
        let condition = Condition::and(vec![
            Condition::equals("lockScope", Value::string(SCOPE)),
            in_set("lockKey", free.iter().cloned()),
            Condition::or(vec![
                Condition::is_null("leaseToken"),
                Condition::less_equal("leaseExpireDate", stamp_value(now)),
            ]),
        ]);
        update_where(
            facade,
            ENTITY,
            &[
                ("leaseOwner", Value::string(member)),
                ("leaseToken", Value::string(&token)),
                ("claimedDate", stamp_value(now)),
                ("leaseExpireDate", stamp_value(until)),
            ],
            &condition,
            Commit::Own,
        )?;
        grants.extend(free.into_iter().map(|key| (key, token.clone())));
    }
    // Another member may have claimed first. Only report live rows acquired by this coordinator.
    mine.clear();
    let current = moqui_core::cluster::db_now(facade);
    let marker = format!("{prefix}:");
    let mut ids = HashSet::new();
    for row in read()?.values() {
        let Some(key) = row.get("lockKey").and_then(Value::as_str) else {
            continue;
        };
        let Some(token) = grants.get(key) else { continue };
        if row.get("leaseOwner").and_then(Value::as_str) == Some(member)
            && row
                .get("leaseToken")
                .and_then(Value::as_str)
                .is_some_and(|held| moqui_lib::codec::constant_time_eq(held.as_bytes(), token.as_bytes()))
            && row
                .get("leaseExpireDate")
                .and_then(value_millis)
                .is_some_and(|date| date > current)
        {
            if let Some(id) = key.strip_prefix(&marker) {
                ids.insert(id.to_string());
                mine.insert(key.to_string(), token.clone());
            }
        }
    }
    facade.with_slot(Claims::default, |claims| {
        let held = claims.0.entry(coordinator).or_default();
        for name in names {
            held.remove(&name);
        }
        held.extend(mine);
    });
    Ok(ids)
}

/// Let every connection of `prefix` that `member` holds go, so another node takes them at its next pass.
///
/// # Errors
///
/// When the lock rows cannot be written.
pub fn release_all(facade: &EntityFacade, prefix: &str, member: &str) -> Result<(), LibError> {
    let coordinator = (prefix.to_string(), member.to_string());
    let grants = facade
        .with_slot(Claims::default, |claims| claims.0.remove(&coordinator))
        .unwrap_or_default();
    if !grants.is_empty() {
        update_where(
            facade,
            ENTITY,
            &[
                ("leaseOwner", Value::Null),
                ("leaseToken", Value::Null),
                ("leaseExpireDate", Value::Null),
            ],
            &owned(member, &grants),
            Commit::Own,
        )?;
    }
    Ok(())
}

/// Whether a member other than `member` holds bridge `bridge_id`'s connection now (its lease not lapsed): a send for
/// it then waits for that node, rather than marking the bridge not connected.
///
/// # Errors
///
/// When the lock row cannot be read.
pub fn held_by_other(
    facade: &EntityFacade,
    prefix: &str,
    bridge_id: &str,
    member: Option<&str>,
) -> Result<bool, LibError> {
    let key = lock_name(prefix, bridge_id);
    let holder = Name::new(SCOPE, &key).holder(facade)?;
    Ok(holder.is_some_and(|h| member != Some(h.owner.as_str()) && h.expires > moqui_core::cluster::db_now(facade)))
}
