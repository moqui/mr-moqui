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

//! `org.moqui.agent.AccountPolicyServices.get#AccountPolicies`: what is allowed to the guarded accounts among some users
//! ([`crate::user::AccountPolicy`], docs/ai/Guarded-Accounts.md), for the services that check a link, a mail account or a call.

use std::collections::BTreeMap;

use moqui_lib::error::Error as LibError;
use moqui_lib::object::Value;

use crate::entity::EntityFacade;
use crate::user::{account_policy_and_row, is_guarded_user};

pub(in crate::service) fn register(
    map: &mut BTreeMap<&'static str, crate::service::rust_services::RustServiceFn>,
) -> Result<(), String> {
    rust_service!(map, get_account_policies)?;
    Ok(())
}

/// The fields of a policy's row that say how it came to be, given as they are.
const OF_THE_ROW: [&str; 3] = ["disabled", "setByUserId", "setDate"];

/// `get#AccountPolicies`: `policyMap`, by user id the policy of each guarded account in `userIdList`. Another account has none.
fn get_account_policies(
    parameters: &BTreeMap<String, Value>,
    _facade: &EntityFacade,
) -> Result<BTreeMap<String, Value>, LibError> {
    let policies = super::shell::user_ids(parameters.get("userIdList"))
        .into_iter()
        .filter(|user| is_guarded_user(user))
        .map(|user| {
            let policy = policy_map(&user);
            (user, policy)
        })
        .collect();
    Ok(BTreeMap::from([("policyMap".to_string(), Value::Map(policies))]))
}

fn policy_map(user_id: &str) -> Value {
    let (policy, row) = account_policy_and_row(user_id);
    let allowed = [
        ("allowLinks", policy.links),
        ("allowOutsideSites", policy.outside_sites),
        ("allowOutsideMail", policy.outside_mail),
        ("allowOutsideCalls", policy.outside_calls),
        ("allowAgentsAround", policy.agents_around),
    ]
    .map(|(name, allowed)| (name.to_string(), Value::Bool(allowed)));
    let of_the_row = row
        .iter()
        .flat_map(|row| OF_THE_ROW.map(|name| (name.to_string(), row.get(name).cloned().unwrap_or(Value::Null))));
    Value::Map(allowed.into_iter().chain(of_the_row).collect())
}
