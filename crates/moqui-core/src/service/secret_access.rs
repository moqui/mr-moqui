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
//! decrypt log and the use log of secrets `seal@secret-access-retention-days` ([`crate::secret_log::purge`]).

use std::collections::BTreeMap;

use moqui_lib::error::Error as LibError;
use moqui_lib::object::Value;

use crate::entity::EntityFacade;

pub(in crate::service) fn register(
    map: &mut BTreeMap<&'static str, crate::service::rust_services::RustServiceFn>,
) -> Result<(), String> {
    rust_service!(map, purge_secret_access_log)?;
    Ok(())
}

/// `purge#SecretAccessLog`: delete the rows older than the retention (`purgedCount`); a page that fails is left for the
/// next run.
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
