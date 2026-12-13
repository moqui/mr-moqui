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
//! node of a cluster holds each bridge's connection, by a row of `moqui.edge.EdgeSenderLock` named
//! `<prefix>:<bridge>` (the replication sender's and the SIP trunks' lock table), claimed and renewed by the node's
//! coordinator in one pass for all its bridges, and taken over by another node once its lease lapses (by the
//! database's clock).

use std::collections::{HashMap, HashSet};
use std::time::Duration;

use moqui_core::entity::{Condition, EntityFacade, EntityValue};
use moqui_lib::error::Error as LibError;
use moqui_lib::object::{to_plain_string, Value};

const LOCK: &str = "moqui.edge.EdgeSenderLock";

fn text(row: &EntityValue, field: &str) -> Option<String> {
    row.get(field).map(to_plain_string).filter(|text| !text.is_empty())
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
    let values = |list: &[String]| list.iter().map(Value::string).collect::<Vec<_>>();
    let now = moqui_core::cluster::db_now(facade);
    let until = now.saturating_add(i64::try_from(lease.as_millis()).unwrap_or(i64::MAX));
    let rows = facade
        .find(LOCK)?
        .condition(Condition::is_in("lockName", values(&names)))
        .use_cache(false)
        .disable_authz()
        .list()?;
    let mut seen: HashMap<String, (String, Option<i64>)> = HashMap::new();
    for row in rows.values() {
        seen.insert(
            text(row, "lockName").unwrap_or_default(),
            (
                text(row, "instanceId").unwrap_or_default(),
                row.get("leaseExpireDate").and_then(moqui_core::user::value_millis),
            ),
        );
    }
    // a bridge's first lock row
    let missing: Vec<String> = names.iter().filter(|name| !seen.contains_key(*name)).cloned().collect();
    for name in &missing {
        let mut row = facade.make_value(LOCK)?;
        row.set("lockName", Value::string(name));
        row.create_if_missing(facade)?;
        seen.insert(name.clone(), (String::new(), None));
    }
    let mine: Vec<String> = names
        .iter()
        .filter(|name| seen.get(*name).is_some_and(|(holder, _)| holder == member))
        .cloned()
        .collect();
    if !mine.is_empty() {
        facade
            .find(LOCK)?
            .condition(Condition::is_in("lockName", values(&mine)))
            .eq("instanceId", Value::string(member))
            .disable_authz()
            .update_all(vec![(
                "leaseExpireDate".to_string(),
                moqui_core::user::stamp_value(until),
            )])?;
    }
    let room = node_max.saturating_sub(mine.len());
    let free: Vec<String> = names
        .iter()
        .filter(|name| {
            seen.get(*name).is_some_and(|(holder, lease)| {
                holder != member && (holder.is_empty() || lease.is_none_or(|at| at <= now))
            })
        })
        .take(room)
        .cloned()
        .collect();
    if !free.is_empty() {
        // taken only while still free or lapsed: another node's claim between the read and here wins
        facade
            .find(LOCK)?
            .condition(Condition::is_in("lockName", values(&free)))
            .condition(Condition::or(vec![
                Condition::is_null("instanceId"),
                Condition::is_null("leaseExpireDate"),
                Condition::less_equal("leaseExpireDate", moqui_core::user::stamp_value(now)),
            ]))
            .disable_authz()
            .update_all(vec![
                ("instanceId".to_string(), Value::string(member)),
                ("claimedDate".to_string(), moqui_core::user::stamp_value(now)),
                ("leaseExpireDate".to_string(), moqui_core::user::stamp_value(until)),
            ])?;
    }
    let held = facade
        .find(LOCK)?
        .condition(Condition::is_in("lockName", values(&names)))
        .eq("instanceId", Value::string(member))
        .condition(Condition::greater(
            "leaseExpireDate",
            moqui_core::user::stamp_value(now),
        ))
        .use_cache(false)
        .disable_authz()
        .list()?;
    let marker = format!("{prefix}:");
    Ok(held
        .values()
        .iter()
        .filter_map(|row| text(row, "lockName"))
        .filter_map(|name| name.strip_prefix(&marker).map(str::to_string))
        .collect())
}

/// Let every connection of `prefix` that `member` holds go, so another node takes them at its next pass.
///
/// # Errors
///
/// When the lock rows cannot be written.
pub fn release_all(facade: &EntityFacade, prefix: &str, member: &str) -> Result<(), LibError> {
    facade
        .find(LOCK)?
        .condition(Condition::like("lockName", Value::string(format!("{prefix}:%"))))
        .eq("instanceId", Value::string(member))
        .disable_authz()
        .update_all(vec![
            ("instanceId".to_string(), Value::Null),
            ("leaseExpireDate".to_string(), Value::Null),
        ])?;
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
    let now = moqui_core::cluster::db_now(facade);
    let row = facade
        .find(LOCK)?
        .eq("lockName", Value::string(lock_name(prefix, bridge_id)))
        .use_cache(false)
        .disable_authz()
        .one()?;
    Ok(row.is_some_and(|row| {
        let holder = text(&row, "instanceId").unwrap_or_default();
        !holder.is_empty()
            && member != Some(holder.as_str())
            && row
                .get("leaseExpireDate")
                .and_then(moqui_core::user::value_millis)
                .is_some_and(|at| at > now)
    }))
}
