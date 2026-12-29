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

//! User preferences, group membership, and permissions, as `UserFacadeImpl` has them.
//!
//! A preference is a process property first, then the user's `UserPreference`, then the
//! `UserGroupPreference` of a group the user is in. `ALL_USERS` is every user's group, so its
//! rows are the defaults.

use std::collections::{BTreeMap, BTreeSet};

use super::authz::membership_open;
use moqui_db::sql::Condition;
use moqui_lib::object::{to_plain_string, Value};

use super::login::{entity_facade, now_effective_value, now_value};
use super::models::{models_refused, ModelUse};
use super::session;
use crate::context::{Error, ExecutionContext};
use crate::entity::EntityValue;
use crate::transaction::TransactionAttribute;

const USER_PREFERENCE: &str = "moqui.security.UserPreference";
const GROUP_PREFERENCE: &str = "moqui.security.UserGroupPreference";
pub(super) const GROUP_MEMBER: &str = "moqui.security.UserGroupMember";
pub(super) const GROUP_PERMISSION: &str = "moqui.security.UserGroupPermission";
const ALL_USERS: &str = "ALL_USERS";

/// The preference for the logged-in user, or the defaults when nobody is logged in.
///
/// # Errors
///
/// Returns an error when the preference rows cannot be read.
pub fn get_preference(key: &str) -> Result<Option<String>, Error> {
    let user_id = session::current_user_id()?;
    get_preference_for(key, user_id.as_deref())
}

/// [`get_preference`] for `user_id`. A process property named `key`, or `key` with `.` as `_`,
/// overrides the database as in Java.
///
/// # Errors
///
/// Returns an error when the preference rows cannot be read.
pub fn get_preference_for(key: &str, user_id: Option<&str>) -> Result<Option<String>, Error> {
    read_preference(key, user_id, None)
}

/// [`get_preference`] through the entity cache, for a preference that is read many times more than it is written (a
/// telemetry level, on every batch and event). A write of the row, or of a group's, takes the cached one away: at once on
/// this server, and on the others of a cluster with the entity cache's own invalidation.
///
/// # Errors
///
/// Returns an error when the preference rows cannot be read.
pub fn get_preference_cached(key: &str) -> Result<Option<String>, Error> {
    let user_id = session::current_user_id()?;
    read_preference(key, user_id.as_deref(), Some(true))
}

/// The logged-in user's own `UserPreference` of `key`, never a group's or a process property's; `None` with no row, with
/// an empty value or with nobody logged in. Read through the entity cache as [`get_preference_cached`] is.
///
/// # Errors
///
/// Returns an error when the preference row cannot be read.
pub fn get_own_preference(key: &str) -> Result<Option<String>, Error> {
    let Some(user_id) = session::current_user_id()?.filter(|id| !id.is_empty()) else {
        return Ok(None);
    };
    let _authz = without_authz();
    let row = entity_facade()?
        .find(USER_PREFERENCE)?
        .use_cache(true)
        .eq("userId", Value::string(user_id))
        .eq("preferenceKey", Value::string(key))
        .one()?;
    Ok(row
        .and_then(|row| text(&row, "preferenceValue"))
        .filter(|value| !value.is_empty()))
}

/// [`get_preference_for`], with `cache` given to the finds of the preference rows (`None`: as the entities say).
fn read_preference(key: &str, user_id: Option<&str>, cache: Option<bool>) -> Result<Option<String>, Error> {
    if key.is_empty() {
        return Ok(None);
    }
    if let Some(value) = property(key) {
        return Ok(Some(value));
    }
    let _authz = without_authz();
    let facade = entity_facade()?;
    let find = |entity: &str| {
        facade.find(entity).map(|find| match cache {
            Some(flag) => find.use_cache(flag),
            None => find,
        })
    };
    if let Some(user_id) = user_id.filter(|id| !id.is_empty()) {
        let row = find(USER_PREFERENCE)?
            .eq("userId", Value::string(user_id))
            .eq("preferenceKey", Value::string(key))
            .one()?;
        if let Some(row) = row {
            return Ok(text(&row, "preferenceValue"));
        }
    }
    let groups = group_values(user_id)?;
    let rows = find(GROUP_PREFERENCE)?
        .condition(Condition::is_in("userGroupId", groups))
        .eq("preferenceKey", Value::string(key))
        .order_by("groupPriority", false)
        .order_by("userGroupId", true)
        .list()?;
    Ok(rows.get(0).and_then(|row| text(row, "preferenceValue")))
}

/// Every preference the logged-in user sees: group values, with the user's own rows over them.
/// An empty value is left out. The caller filters by key, as Java's `keyRegexp` does.
///
/// # Errors
///
/// Returns an error when the preference rows cannot be read.
pub fn get_preferences() -> Result<BTreeMap<String, String>, Error> {
    let user_id = session::current_user_id()?;
    let _authz = without_authz();
    let facade = entity_facade()?;
    let mut out = BTreeMap::new();
    // Reverse of the single-key order, so the value that wins there is written last here.
    let groups = facade
        .find(GROUP_PREFERENCE)?
        .condition(Condition::is_in("userGroupId", group_values(user_id.as_deref())?))
        .order_by("groupPriority", true)
        .order_by("userGroupId", false)
        .list()?;
    let own = match user_id.as_deref().filter(|id| !id.is_empty()) {
        Some(user_id) => facade
            .find(USER_PREFERENCE)?
            .eq("userId", Value::string(user_id))
            .list()?
            .values()
            .to_vec(),
        None => Vec::new(),
    };
    for row in groups.iter().chain(own.iter()) {
        let (Some(key), Some(value)) = (text(row, "preferenceKey"), text(row, "preferenceValue")) else {
            continue;
        };
        if !value.is_empty() {
            out.insert(key, value);
        }
    }
    Ok(out)
}

/// Create or update the logged-in user's `UserPreference`.
///
/// A failed write is rolled back and logged, and is not the caller's error, as in Java. A check for changes
/// (watch/check.rs) sets none: what a page remembers of its user as it is made, such as what they opened last, is of
/// the page they opened.
///
/// # Errors
///
/// Returns an error when nobody is logged in, when `key` is an appearance preference the user's Quasar theme does
/// not let the user change (`STRT_APPEARANCE_POLICY`, docs/ui/Qvt-Client.md), or when it is one that only the user sets
/// and somebody or something else is at work ([`is_themselves`]).
pub fn set_preference(key: &str, value: Option<&str>) -> Result<(), Error> {
    let Some(user_id) = session::current_user_id()?.filter(|id| !id.is_empty()) else {
        return Err(Error::new(format!(
            "Cannot set preference with key {key}, no user logged in."
        )));
    };
    if crate::screen::sri::appearance::is_appearance_key(key) {
        let policy = crate::screen::sri::appearance::appearance_policy_for_user(Some(&user_id));
        if let Some(reason) = policy.denial(key) {
            return Err(Error::new(format!("Cannot set preference {key}: {reason}")));
        }
    }
    assert_own_preference(&user_id, key, value)?;
    if crate::watch::check::checking() {
        return Ok(());
    }
    let _authz = without_authz();
    let facade = entity_facade()?;
    let mut row = facade.make_value(USER_PREFERENCE)?;
    row.set("userId", Value::string(&user_id));
    row.set("preferenceKey", Value::string(key));
    row.set("preferenceValue", value.map_or(Value::Null, Value::string));
    let tx = facade.transactions_for(USER_PREFERENCE)?;
    let written = tx.run(TransactionAttribute::UseOrBegin, None, || row.create_or_update(&facade));
    match written {
        Err(err) => tracing::error!(error = %err, user_id = %user_id, key = %key, "Error saving UserPreference"),
        // the response of a web request tells the page, which applies what the shell reads (moqui.applyPreference)
        Ok(_) => crate::web::note_changed_preference(key, value),
    }
    Ok(())
}

/// Refuse a value of a preference that only its user sets (`own-preference` of the conf), but for those the conf lets others
/// set, where the user `user_id` is not at work here themselves ([`is_themselves`]). [`set_preference`] asks it, and the rule
/// `UserPreferenceOwn` of each write of the entity, whoever makes it.
///
/// # Errors
///
/// Returns an error for a value that is refused.
pub fn assert_own_preference(user_id: &str, key: &str, value: Option<&str>) -> Result<(), Error> {
    let open = ExecutionContext::with_current(|ec| ec.factory().own_preference(key)).flatten();
    let is_refused = open.is_some_and(|open| !open.iter().any(|one| Some(one.as_str()) == value));
    if is_refused && !(session::current_user_id()?.as_deref() == Some(user_id) && is_themselves()) {
        return Err(Error::new(format!(
            "Cannot set preference {key}: only the user can choose it, on a page of their own"
        )));
    }
    Ok(())
}

/// Whether the user is at work here themselves: no agent for them, no credential made for less than all they may do, and
/// nobody in their name.
fn is_themselves() -> bool {
    use super::withhold;
    withhold::agent_at_work().is_none() && !withhold::acts_by_narrow_credential() && session::is_own()
}

/// `ALL_USERS` and each group `user_id` has an open membership in now, by the clock, as Java's `getUserGroupIdSet`
/// (the groups authorization reads).
///
/// # Errors
///
/// Returns an error when the membership rows cannot be read.
pub fn user_group_ids(user_id: Option<&str>) -> Result<BTreeSet<String>, Error> {
    let mut groups = BTreeSet::from([ALL_USERS.to_string()]);
    if let Some(user_id) = user_id.filter(|id| !id.is_empty()) {
        groups.extend(groups_at(user_id, &now_value())?);
    }
    Ok(groups)
}

/// The groups `user_id` has a membership in at `now`.
fn groups_at(user_id: &str, now: &Value) -> Result<BTreeSet<String>, Error> {
    let _authz = without_authz();
    let facade = entity_facade()?;
    let rows = facade.find(GROUP_MEMBER)?.eq("userId", Value::string(user_id)).list()?;
    Ok(rows
        .iter()
        .filter(|row| membership_open(row, now))
        .filter_map(|row| text(row, "userGroupId").filter(|id| !id.is_empty()))
        .collect())
}

/// True when the logged-in user is in `user_group_id` at the effective time (`ec.user.nowTimestamp`), as Java's
/// `isInGroup`. Everyone is in `ALL_USERS`.
///
/// # Errors
///
/// Returns an error when the membership rows cannot be read.
pub fn is_in_group(user_group_id: &str) -> Result<bool, Error> {
    if user_group_id == ALL_USERS {
        return Ok(true);
    }
    let Some(user_id) = session::current_user_id()?.filter(|id| !id.is_empty()) else {
        return Ok(false);
    };
    Ok(groups_at(&user_id, &now_effective_value())?.contains(user_group_id))
}

/// True when a group the logged-in user is in grants `user_permission_id`, both rows in date at the effective time
/// (`ec.user.nowTimestamp`), as Java's `hasPermission`.
///
/// Java reads the `UserPermissionCheck` view. This reads its two member entities.
///
/// # Errors
///
/// Returns an error when the rows cannot be read.
pub fn has_permission(user_permission_id: &str) -> Result<bool, Error> {
    let Some(user_id) = session::current_user_id()?.filter(|id| !id.is_empty()) else {
        return Ok(false);
    };
    // a request signed in by an app password, an access token or a key made for one service holds no sealed permission
    // (plans/archive/Sealed-Secrets.md §3.6 "Credential scope"): a stolen one acts only within its scope
    if !super::signin_core::sealed_permission_allowed(user_permission_id)
        && crate::service::sealed_permissions().contains(user_permission_id)
    {
        return Ok(false);
    }
    user_has_permission(&user_id, user_permission_id)
}

/// [`has_permission`] for `user_id`, who need not be logged in: internal work for another user (a chat agent that runs as
/// a message's sender). False for a permission the session's user turned off for agents when `user_id` is that user
/// ([`super::withhold`]).
///
/// # Errors
///
/// Returns an error when the rows cannot be read.
pub fn user_has_permission(user_id: &str, user_permission_id: &str) -> Result<bool, Error> {
    // turned off for agents by the session's user (user/withhold.rs): not held for this login
    if super::withhold::permission_withheld(user_id, user_permission_id) {
        return Ok(false);
    }
    if !user_granted(user_id, user_permission_id, &now_effective_value())? {
        return Ok(false);
    }
    // nor does an external user or a guarded account ever hold the agent permissions, whatever group grants them
    Ok(!AGENT_PERMISSIONS.contains(&user_permission_id) || !models_refused(user_id, ModelUse::Agent))
}

/// The framework permission of a user from outside the organization that runs the server: a client contact, a vendor's
/// or partner's user. Such a user reaches no room bound to a record (`org.moqui.chat.ChatServices`: not as a member
/// either, and `check#RecordVisible` answers false for them whatever the app's hook says), no public room but as a
/// member, no record folder of a records drive (`FileServices.get#DriveAccess`, over the screens, WebDAV and SFTP),
/// is an outside account ([`is_outside_account`]: no other user's presence, no Constitution, no terminal), and never
/// holds the agent permissions ([`AGENT_PERMISSIONS`]: no Assist, chat agents, AI tasks, A2A, MCP or the LLM gateway).
/// The framework grants it to no group; an app grants it to its group of outside users (IronStone BOSS:
/// `BOSS_PROJECT_CLIENT`).
pub const EXTERNAL_USER: &str = "EXTERNAL_USER";

/// The permissions a user the models are refused to ([`models_refused`]: an external user, a guarded account) never holds.
pub const AGENT_PERMISSIONS: &[&str] = &[
    "AgentUse",
    "AgentAdmin",
    "AgentAudit",
    "AgentWatchAll",
    "LlmGatewayUse",
    "A2aServerUse",
    "McpServerUse",
];

/// Whether `user_id` holds [`EXTERNAL_USER`]. A failure to read the rows counts as external (logged): what an external
/// user is refused, an internal user can do without for the moment.
pub fn is_external_user(user_id: &str) -> bool {
    if user_id.is_empty() {
        return false;
    }
    // on the clock, not the effective time: mr-moqui's own gate (no Java counterpart), so a user made external is
    // external while code has set an earlier time
    match user_granted(user_id, EXTERNAL_USER, &now_value()) {
        Ok(external) => external,
        Err(err) => {
            tracing::error!("Could not read whether user {user_id} is external, treating them as external: {err}");
            true
        }
    }
}

/// Whether the logged-in user holds [`EXTERNAL_USER`]; false without a user (system work).
pub fn current_user_external() -> bool {
    match session::current_user_id() {
        Ok(Some(user_id)) => is_external_user(&user_id),
        Ok(None) => false,
        Err(err) => {
            tracing::error!("Could not read the current user, treating them as external: {err}");
            true
        }
    }
}

/// Whether the account `user_id` is one from outside: it holds [`EXTERNAL_USER`], or is in no group besides `ALL_USERS`
/// (nobody gave it anything, such as a customer who registered). Any other group makes it an insider's, `ADMIN` too. An
/// empty id is no account: false. A failure to read the rows counts as outside (logged). What an outside account is
/// refused: others' presence, the Constitution, the terminal. The rules of records, rooms and models ask
/// [`is_external_user`].
pub fn is_outside_account(user_id: &str) -> bool {
    outside_account(user_id).unwrap_or_else(|err| {
        tracing::error!("Could not read whether the account {user_id} is one from outside, treating it as one: {err}");
        true
    })
}

/// [`is_outside_account`], for a check of something already open, which a failed read does not end.
///
/// # Errors
///
/// Returns an error when the rows cannot be read.
pub fn outside_account(user_id: &str) -> Result<bool, Error> {
    if user_id.is_empty() {
        return Ok(false);
    }
    // on the clock, as is_external_user
    let now = now_value();
    if groups_at(user_id, &now)?.iter().all(|group| group == ALL_USERS) {
        return Ok(true);
    }
    user_granted(user_id, EXTERNAL_USER, &now)
}

/// Whether the logged-in user's account is one from outside ([`is_outside_account`]); false without a user (system work).
pub fn current_user_outside() -> bool {
    match session::current_user_id() {
        Ok(user_id) => is_outside_account(user_id.as_deref().unwrap_or_default()),
        Err(err) => {
            tracing::error!("Could not read the current user, treating their account as one from outside: {err}");
            true
        }
    }
}

/// Whether a group `user_id` is in grants `user_permission_id`, both rows in date at `now`: the effective time for
/// `hasPermission`, as Java's `hasPermissionById` with `nowTimestamp` (found while fixing SEC-BOS-97: this read the
/// clock), and the clock for [`EXTERNAL_USER`] and [`super::GUARDED_ACCOUNT`].
pub(super) fn user_granted(user_id: &str, user_permission_id: &str, now: &Value) -> Result<bool, Error> {
    let _authz = without_authz();
    let facade = entity_facade()?;
    let members = facade.find(GROUP_MEMBER)?.eq("userId", Value::string(user_id)).list()?;
    for member in members.iter().filter(|row| membership_open(row, now)) {
        let Some(group) = text(member, "userGroupId") else {
            continue;
        };
        let grants = facade
            .find(GROUP_PERMISSION)?
            .eq("userGroupId", Value::string(group))
            .eq("userPermissionId", Value::string(user_permission_id))
            .list()?;
        if grants.iter().any(|row| membership_open(row, now)) {
            return Ok(true);
        }
    }
    Ok(false)
}

fn group_values(user_id: Option<&str>) -> Result<Vec<Value>, Error> {
    Ok(user_group_ids(user_id)?.into_iter().map(Value::String).collect())
}

/// The process property or environment value (`.env` included) of `key`, never one that holds a secret: a preference is
/// read by any screen or script, also one an agent proposed, so a key named as a password, token, API key or conf
/// attribute is read from the preference rows alone ([`crate::context::identity::script_refused_property`], as for
/// `System.getProperty` in a script).
fn property(key: &str) -> Option<String> {
    // nor any to proposed code, which has no environment ([`crate::context::proposed`])
    if crate::context::identity::script_refused_property(key) || moqui_lib::proposal::current().is_some() {
        return None;
    }
    let value = moqui_lib::env::get_prop_or_env(key);
    if !value.is_empty() {
        return Some(value);
    }
    let underscore = key.replace('.', "_");
    if underscore == key {
        return None;
    }
    Some(moqui_lib::env::get_prop_or_env(&underscore)).filter(|value| !value.is_empty())
}

pub(super) fn text(row: &EntityValue, field: &str) -> Option<String> {
    match row.get(field) {
        None | Some(Value::Null) => None,
        Some(value) => Some(to_plain_string(value)),
    }
}

fn without_authz() -> Option<crate::context::AuthzGuard> {
    ExecutionContext::with_current(|ctx| ctx.disable_authz())
}

#[cfg(test)]
#[path = "preference_tests.rs"]
mod tests;
