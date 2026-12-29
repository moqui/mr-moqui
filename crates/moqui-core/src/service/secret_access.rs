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

//! `org.moqui.admin.AuditServices.purge#SecretAccessLog` (plans/archive/Sealed-Secrets.md §3.10): the daily job that keeps the
//! decrypt log and the use log of secrets `seal@secret-access-retention-days` ([`crate::secret_log::purge`]), and
//! `purge#EntityAuditLog`, the daily job that deletes the old audit log rows of the entities an administrator names.

use std::collections::BTreeMap;

use moqui_lib::error::Error as LibError;
use moqui_lib::object::Value;

use crate::context::ExecutionContext;
use crate::entity::EntityFacade;

pub(in crate::service) fn register(
    map: &mut BTreeMap<&'static str, crate::service::rust_services::RustServiceFn>,
) -> Result<(), String> {
    rust_service!(map, purge_secret_access_log)?;
    rust_service!(map, purge_entity_audit_log)?;
    Ok(())
}

/// `purge#SecretAccessLog`: delete the rows older than the retention (`purgedCount`); a chunk that fails is left for the
/// next run, and the call is an error.
fn purge_secret_access_log(
    _parameters: &BTreeMap<String, Value>,
    facade: &EntityFacade,
) -> Result<BTreeMap<String, Value>, LibError> {
    let now = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map_or(0, |elapsed| i64::try_from(elapsed.as_millis()).unwrap_or(i64::MAX));
    let purged = crate::secret_log::purge(facade, now)?;
    Ok(BTreeMap::from([(
        "purgedCount".to_string(),
        Value::I64(i64::try_from(purged).unwrap_or(i64::MAX)),
    )]))
}

const AUDIT_LOG: &str = "moqui.entity.EntityAuditLog";

/// `purge#EntityAuditLog`: delete the audit log rows of `entityNames` (comma separated) more than `daysToKeep` days old
/// (`recordsRemoved`). Nothing without both. The log is create-only, so a script cannot delete from it; this is the one
/// way, for the job with no user signed in or a holder of `ADMIN_OPERATION_MANAGE`, who may also set the job's
/// parameters. What of one entity cannot be deleted is left for the next run, the others go on, and the call is an error
/// that names it.
fn purge_entity_audit_log(
    parameters: &BTreeMap<String, Value>,
    facade: &EntityFacade,
) -> Result<BTreeMap<String, Value>, LibError> {
    let removed = |count: i64| BTreeMap::from([("recordsRemoved".to_string(), Value::I64(count))]);
    let number = |name: &str| {
        let value = parameters.get(name).cloned().unwrap_or(Value::Null);
        match moqui_lib::object::basic_convert(&value, "Long").value {
            Value::I64(number) => number,
            _ => 0,
        }
    };
    let signed_in = crate::user::current_user_id()?.is_some_and(|user| !user.is_empty());
    if signed_in && !crate::user::has_permission("ADMIN_OPERATION_MANAGE").unwrap_or(false) {
        ExecutionContext::with_current(|ctx| {
            ctx.message()
                .add_error("Purging the audit log needs the ADMIN_OPERATION_MANAGE permission");
        });
        return Ok(removed(0));
    }
    let names = parameters
        .get("entityNames")
        .and_then(Value::as_str)
        .unwrap_or_default();
    let days = number("daysToKeep");
    if days <= 0 {
        return Ok(removed(0));
    }
    let cutoff = jiff::Timestamp::now()
        .checked_sub(jiff::SignedDuration::from_hours(days.saturating_mul(24)))
        .map_err(|err| LibError::new(err.to_string()))?;
    let seconds = u64::try_from(number("maxSeconds")).unwrap_or(0);
    let deadline = std::time::Instant::now() + std::time::Duration::from_secs(seconds);
    let _authz = ExecutionContext::with_current(ExecutionContext::disable_authz);
    let mut count = 0_i64;
    let mut failed = Vec::new();
    for name in names.split(',').map(str::trim).filter(|name| !name.is_empty()) {
        // a name with a mistake in it would keep everything without a word
        if facade.with_entity(name, |_, _, _| Ok(())).is_err() {
            tracing::warn!("Not purging the audit log of {name}: no such entity");
            continue;
        }
        let purged = facade
            .find(AUDIT_LOG)?
            .eq("changedEntityName", Value::string(name))
            .condition(moqui_db::sql::Condition::less("changedDate", Value::Timestamp(cutoff)))
            .purge_create_only(Some(deadline))?;
        if purged.deleted > 0 {
            tracing::info!(
                "Removed {} audit log rows of {name} more than {days} days old",
                purged.deleted
            );
        }
        count = count.saturating_add(purged.deleted);
        if purged.failed_chunks > 0 {
            failed.push(format!("{} chunks of {name}", purged.failed_chunks));
        }
    }
    if !failed.is_empty() {
        return Err(LibError::new(format!(
            "The audit log was not purged of {} and they are left for the next run; {count} rows were deleted",
            failed.join(", ")
        )));
    }
    Ok(removed(count))
}

#[cfg(test)]
#[path = "secret_access_tests.rs"]
mod tests;
