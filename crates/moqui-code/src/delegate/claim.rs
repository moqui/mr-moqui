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

//! Path claims (plan 33 §3, AM-08): a peer reserves a proposed edit path to coordinate work. The key is the
//! canonical root-relative path, so two spellings of one path meet on one row. A claim gives no write authority:
//! the workspace service keeps the write slot.

use moqui_core::entity::EntityFacade;
use moqui_lib::error::Error;
use moqui_lib::object::Value;

use super::{admit, refuse, Caller, Op, Refusal, CHANNEL, CLAIM};
use crate::support::{in_tx, int_of, stamp, text_of};

/// The canonical form of a root-relative path: no empty or `.` parts, `..` folded, no escape above the root. `None`
/// for an absolute path, a backslash, a NUL, or an escape.
#[must_use]
pub fn canonical(path: &str) -> Option<String> {
    if path.is_empty() || path.starts_with('/') || path.contains('\\') || path.contains('\0') {
        return None;
    }
    let mut parts: Vec<&str> = Vec::new();
    for part in path.split('/') {
        match part {
            "" | "." => {}
            ".." => {
                parts.pop()?;
            }
            part => parts.push(part),
        }
    }
    (!parts.is_empty()).then(|| parts.join("/"))
}

fn row(
    facade: &EntityFacade,
    channel: &str,
    project: &str,
    path: &str,
) -> Result<Option<moqui_core::entity::EntityValue>, Error> {
    facade
        .find(CLAIM)?
        .eq("channelId", Value::string(channel))
        .eq("projectId", Value::string(project))
        .eq("path", Value::string(path))
        .for_update(true)
        .disable_authz()
        .one()
}

/// Claim paths in a project, all or none. Paths the caller already holds stay its own. Returns the claim ID.
///
/// # Errors
///
/// A database error.
pub fn claim(
    facade: &EntityFacade,
    caller: &Caller,
    channel: &str,
    project: &str,
    paths: &[&str],
    now: i64,
) -> Result<Result<String, Refusal>, Error> {
    let mut canon = Vec::new();
    for path in paths {
        canon.push(refuse!(canonical(path).ok_or(Refusal::BadPath)));
    }
    canon.sort();
    canon.dedup();
    if canon.is_empty() {
        return Ok(Err(Refusal::BadPath));
    }
    in_tx(facade, CHANNEL, || {
        let admitted = refuse!(admit(
            facade,
            channel,
            &caller.run_id,
            caller.workload_gen,
            Op::Claim,
            now
        )?);
        let mut free = Vec::new();
        for path in &canon {
            match row(facade, channel, project, path)? {
                Some(held) => {
                    let holder = text_of(&held, "holderRunId").unwrap_or_default();
                    if holder != caller.run_id {
                        return Ok(Err(Refusal::ClaimConflict {
                            path: path.clone(),
                            holder,
                        }));
                    }
                }
                None => free.push(path),
            }
        }
        let claim_id = moqui_core::entity::sequenced_id_primary(facade, CLAIM, None, Some(1))?;
        for path in free {
            let mut new = facade.make_value(CLAIM)?;
            new.set("channelId", Value::string(channel));
            new.set("projectId", Value::string(project));
            new.set("path", Value::string(path));
            new.set("claimId", Value::string(&claim_id));
            new.set("holderRunId", Value::string(&caller.run_id));
            new.set(
                "grantVersion",
                Value::I64(int_of(&admitted.channel, "grantVersion").unwrap_or(0)),
            );
            new.set("createdDate", stamp(now));
            new.create(facade)?;
        }
        Ok(Ok(claim_id))
    })
}

/// Release one claim of the caller. Returns how many paths it freed.
///
/// # Errors
///
/// A database error.
pub fn release(
    facade: &EntityFacade,
    caller: &Caller,
    channel: &str,
    claim_id: &str,
    now: i64,
) -> Result<Result<usize, Refusal>, Error> {
    in_tx(facade, CHANNEL, || {
        refuse!(admit(
            facade,
            channel,
            &caller.run_id,
            caller.workload_gen,
            Op::Claim,
            now
        )?);
        let rows = facade
            .find(CLAIM)?
            .eq("channelId", Value::string(channel))
            .eq("claimId", Value::string(claim_id))
            .disable_authz()
            .list()?
            .into_values();
        if rows
            .iter()
            .any(|r| text_of(r, "holderRunId").as_deref() != Some(caller.run_id.as_str()))
        {
            return Ok(Err(Refusal::NotHolder));
        }
        for r in &rows {
            r.delete(facade)?;
        }
        Ok(Ok(rows.len()))
    })
}

/// The holder of a path claim, for the user view.
///
/// # Errors
///
/// A database error.
pub fn holder(facade: &EntityFacade, channel: &str, project: &str, path: &str) -> Result<Option<String>, Error> {
    let Some(path) = canonical(path) else {
        return Ok(None);
    };
    Ok(facade
        .find(CLAIM)?
        .eq("channelId", Value::string(channel))
        .eq("projectId", Value::string(project))
        .eq("path", Value::string(path))
        .disable_authz()
        .one()?
        .and_then(|r| text_of(&r, "holderRunId")))
}

/// Release every claim of a run on a channel (it finished or left).
pub(crate) fn release_run(facade: &EntityFacade, channel: &str, run: &str) -> Result<(), Error> {
    for r in facade
        .find(CLAIM)?
        .eq("channelId", Value::string(channel))
        .eq("holderRunId", Value::string(run))
        .disable_authz()
        .list()?
        .into_values()
    {
        r.delete(facade)?;
    }
    Ok(())
}
