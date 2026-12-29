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

//! The `UserSecurityChecks` calls that `Security.eecas.xml` makes, as Rust: only a member of a
//! privileged group may change that group's membership, only a holder of a sealed permission may
//! grant it, and only a `DATABASE_ADMIN` holder may write a DataDocument field expression. Each
//! grant check exempts only trusted data-file loading. An ordinary disabled scope carries no authority.

use std::cell::Cell;
use std::collections::BTreeSet;

use moqui_lib::error::Error;
use moqui_lib::object::Value;

use super::eca::to_lib;
use super::util::now_stamp;
use crate::context::ExecutionContext;
use crate::entity::{EntityFacade, EntityValue};
use crate::user::{grant_not_ended, grant_open};

const DEFAULT_PRIVILEGED_GROUPS: &str = "ADMIN,ADMIN_ADV,SYSMSG_RECEIVE";
const DEFAULT_SEALED_PERMISSIONS: &str =
    "GROOVY_SHELL_WEB,SQL_RUNNER_WEB,SSH_SHELL,TERMINAL_HOST,LOAD_RUNNER,INSTANCE_ADMIN,ADMIN_LOGIN_AS,ADMIN_PASSWORD,SearchRemote,DashboardRemote,REST_SCHEMA,LlmGatewayUse,COMPONENT_DEPLOY,CONF_EDIT,LISTENER_CONTROL,DATABASE_ADMIN,DATABASE_EXTERNAL,ADMIN_CONSTITUTION_GLOBAL,ADMIN_IDENTITY_GLOBAL,ADMIN_ACCESS_MANAGE,ADMIN_BACKUP_DOWNLOAD,GIT_CI_ADMIN,GIT_REPOSITORY_ADMIN,REPORT_SAVE_LOCATION,ENCRYPTION_REWRAP,KEY_ROTATE,VAULT_ADMIN,VAULT_RECOVERY,AgentCodeHost,AgentCodeAdmin,MESH_ADMIN,MESH_ADMIN_TRUST,MESH_RADIO_KEY,ML_MODEL_ADMIN,WIKI_ANY_HTML";

/// How many times `UserSecurityChecks` ran on this thread, for a load report to show the ECAs fired.
pub fn security_checks_run() -> u64 {
    SECURITY_CHECKS.with(Cell::get)
}

thread_local! {
    static SECURITY_CHECKS: Cell<u64> = const { Cell::new(0) };
}

#[cfg(test)]
thread_local! {
    /// Whether [`assert_sealed_permission_grant`] ran on this thread, for the tests that check the SECA fires.
    static SEALED_ENTERED: Cell<bool> = const { Cell::new(false) };
}

#[cfg(test)]
fn note_sealed_grant() {
    SEALED_ENTERED.with(|entered| entered.set(true));
}

#[cfg(test)]
pub(super) fn sealed_grant_entered() -> bool {
    SEALED_ENTERED.with(|cell| cell.get())
}

#[cfg(test)]
pub(super) fn reset_sealed_grant() {
    SEALED_ENTERED.with(|cell| cell.set(false));
}

pub(crate) fn assert_privileged_group_membership(facade: &EntityFacade, user_group_id: &str) -> Result<(), Error> {
    SECURITY_CHECKS.with(|count| count.set(count.get() + 1));
    if user_group_id.trim().is_empty() {
        return Err(Error::new("Missing group for membership check"));
    }
    if !privileged_groups().contains(user_group_id) {
        return Ok(());
    }
    if crate::entity::load_feed::seed_load_running()
        || (crate::user::withhold::floor_scope().is_none()
            && without_authz(|| user_in_group(facade, user_group_id))?)
    {
        // a member of a privileged group added, changed or ended: an alert outside the server (Sealed-Secrets §3.12),
        // not for a seed or install load's own rows
        if !crate::entity::load_feed::seed_load_running() {
            crate::security_events::note(
                crate::security_events::PRIVILEGED_MEMBER,
                &format!("a membership of the privileged group {user_group_id} is written"),
            );
        }
        return Ok(());
    }
    Err(crate::context::Error::of_kind(
        crate::context::ErrorKind::Unauthorized,
        format!("User is not authorized to change membership of group {user_group_id}"),
    )
    .into())
}

pub(crate) fn assert_sealed_permission_grant(facade: &EntityFacade, user_permission_id: &str) -> Result<(), Error> {
    SECURITY_CHECKS.with(|count| count.set(count.get() + 1));
    #[cfg(test)]
    note_sealed_grant();
    if user_permission_id.trim().is_empty() {
        return Err(Error::new("Missing permission for grant check"));
    }
    if crate::entity::load_feed::seed_load_running() {
        return Ok(());
    }
    if !sealed_permissions().contains(user_permission_id) {
        return Ok(());
    }
    if without_authz(|| user_has_permission(facade, user_permission_id))? {
        return Ok(());
    }
    Err(crate::context::Error::of_kind(
        crate::context::ErrorKind::Unauthorized,
        format!(
            "User is not authorized to grant permission {user_permission_id}{}",
            crate::user::withhold::permission_note(user_permission_id)
        ),
    )
    .into())
}

/// Refuses a membership in a group that grants a sealed permission unless the user holds each sealed permission the group
/// grants (one not ended: open or starting later), so a sealed grant is not passed on through a group that is not
/// privileged (impl-admin F-P3-3): a membership carries the group's grants as surely as the grant row does, and only a
/// holder may grant a sealed permission. A change that only ends a membership sooner (`ends_sooner`: an update whose end
/// is set and not later than the stored one) is allowed, as is a trusted data-file load. The converse, granting a sealed permission to a group that has members, is [`assert_sealed_permission_grant`].
pub(crate) fn assert_sealed_group_membership(
    facade: &EntityFacade,
    user_group_id: &str,
    ends_sooner: bool,
) -> Result<(), Error> {
    SECURITY_CHECKS.with(|count| count.set(count.get() + 1));
    if user_group_id.trim().is_empty() {
        return Err(Error::new("Missing group for sealed membership check"));
    }
    if ends_sooner {
        return Ok(());
    }
    if crate::entity::load_feed::seed_load_running() {
        return Ok(());
    }
    let sealed = sealed_permissions();
    let missing = without_authz(|| {
        let now = now_stamp();
        let grants = facade
            .find("moqui.security.UserGroupPermission")?
            .eq("userGroupId", Value::string(user_group_id))
            .list()?;
        let mut carried: BTreeSet<String> = BTreeSet::new();
        for grant in grants.values() {
            let permission_id = row_text(grant, "userPermissionId");
            if sealed.contains(&permission_id) && grant_not_ended(grant.get("thruDate"), &now) {
                carried.insert(permission_id);
            }
        }
        for permission_id in carried {
            if !user_has_permission(facade, &permission_id)? {
                return Ok(Some(permission_id));
            }
        }
        Ok(None)
    })?;
    match missing {
        None => Ok(()),
        Some(permission_id) => Err(crate::context::Error::of_kind(
            crate::context::ErrorKind::Unauthorized,
            format!(
                "User is not authorized to change membership of group {user_group_id}, which grants the sealed permission {permission_id}{}",
                crate::user::withhold::permission_note(&permission_id)
            ),
        )
        .into()),
    }
}

/// Whether a membership write only ends the membership sooner: an update (`stored` the row before it) whose end `thru` is
/// set and not later than the stored end (an open stored end is the latest). A create, a stored row missing, an open or
/// later end, or dates that do not compare widen or may widen it.
pub(crate) fn membership_ends_sooner(thru: &Value, stored: Option<&Value>) -> bool {
    let Some(stored) = stored else {
        return false;
    };
    let Some(thru) = as_stamp(thru) else {
        return false;
    };
    if stored.is_null() {
        return true;
    }
    let Some(stored) = as_stamp(stored) else {
        return false;
    };
    moqui_lib::object::compare_obj(&thru, &stored).is_ok_and(std::cmp::Ordering::is_le)
}

/// A date value as a Timestamp, or None when it is empty or does not convert.
fn as_stamp(value: &Value) -> Option<Value> {
    if moqui_lib::object::is_empty(value) {
        return None;
    }
    let converted = moqui_lib::object::basic_convert(value, "Timestamp").value;
    matches!(converted, Value::Timestamp(_)).then_some(converted)
}

/// The permission that writing a DataDocument field expression needs. An expression is script that runs, as whoever
/// reads the document, on the server, which is data manipulation that ends in code running, as `DATABASE_ADMIN` allows.
const DOCUMENT_EXPRESSION_PERMISSION: &str = "DATABASE_ADMIN";

/// Refuses a create or update of a `DataDocumentField` whose `fieldPath` is an expression (it has a `(`; the
/// document reads its last element as script) unless the user has `DATABASE_ADMIN`. A path with no `(` and a delete
/// (`field_path` empty) are allowed, as is any write while authorization is disabled, as a data load runs.
pub(crate) fn assert_document_expression(facade: &EntityFacade, field_path: &str) -> Result<(), Error> {
    SECURITY_CHECKS.with(|count| count.set(count.get() + 1));
    if !field_path.contains('(') {
        return Ok(());
    }
    require_document_script(facade, "A DataDocument field expression")
}

/// Refuses a `DataDocument` `documentTitle`, or a `DataDocumentLink` `linkUrl` or `label`, that is a template (it has
/// `${`, which runs as script when a search hit or a notification of the document is shown) unless the user has
/// `DATABASE_ADMIN` (plans/archive/Security-Review.md SEC-SCR-05). Plain text, and any write while authorization is disabled,
/// are allowed.
pub(crate) fn assert_document_template(facade: &EntityFacade, text: &str) -> Result<(), Error> {
    SECURITY_CHECKS.with(|count| count.set(count.get() + 1));
    if !text.contains("${") {
        return Ok(());
    }
    require_document_script(facade, "A DataDocument title or link template")
}

/// Refuses a `DataDocumentLink` `linkCondition`, a script condition, unless the user has `DATABASE_ADMIN`; an empty
/// one, and any write while authorization is disabled, are allowed.
pub(crate) fn assert_document_condition(facade: &EntityFacade, condition: &str) -> Result<(), Error> {
    SECURITY_CHECKS.with(|count| count.set(count.get() + 1));
    if condition.trim().is_empty() {
        return Ok(());
    }
    require_document_script(facade, "A DataDocument link condition")
}

/// Refuses stored text that is a template (it has `${`), run as script where the record is used (an email template's
/// subject or sender, an attachment's file name, a message remote's send URL, a subscreen row's menu title), unless the
/// user has [`DOCUMENT_EXPRESSION_PERMISSION`], the permission for script stored in records (plans/archive/Security-Review-Medium.md
/// SEC-SCR-06, SEC-SCR-12). Plain text, and any write while authorization is disabled (a data load), are allowed.
pub(crate) fn assert_stored_template(facade: &EntityFacade, text: &str, what: &str) -> Result<(), Error> {
    SECURITY_CHECKS.with(|count| count.set(count.get() + 1));
    if !text.contains("${") {
        return Ok(());
    }
    require_document_script(facade, &stored_what(what, "template"))
}

/// Refuses a stored expression that is not empty (a filter map, an apply or attachment condition, an identity mapping's
/// expression), run as script where the record is used, unless the user has [`DOCUMENT_EXPRESSION_PERMISSION`]
/// (SEC-SCR-06). An empty one, and any write while authorization is disabled, are allowed.
pub(crate) fn assert_stored_expression(facade: &EntityFacade, text: &str, what: &str) -> Result<(), Error> {
    SECURITY_CHECKS.with(|count| count.set(count.get() + 1));
    if text.trim().is_empty() {
        return Ok(());
    }
    require_document_script(facade, &stored_what(what, "expression"))
}

/// Refuses a `DbFormFieldAttribute` that is not data in every render mode (`screen::db_form::attribute_is_data`: a text
/// that is shown, a number, a flag, a date type or format): the rest is a part of the form's source, which the renders
/// evaluate, unless the user has [`DOCUMENT_EXPRESSION_PERMISSION`]. Any write while authorization is disabled is allowed.
pub(crate) fn assert_form_attribute(facade: &EntityFacade, name: &str, value: &str) -> Result<(), Error> {
    SECURITY_CHECKS.with(|count| count.set(count.get() + 1));
    if crate::screen::db_form::attribute_is_data(name, value) {
        return Ok(());
    }
    require_document_script(facade, &format!("The form field attribute {name}"))
}

/// Refuses a `LocalizedMessage` whose `localized` text adds a `${}` expression to its `original`
/// (`l10n::translation_adds_expression`; a message key's template counts as adding) unless the user has
/// [`DOCUMENT_EXPRESSION_PERMISSION`]: the text is expanded as a template wherever the original is (SEC-SCR-06). A
/// translation that keeps the original's placeholders, and any write while authorization is disabled, are allowed.
pub(crate) fn assert_translation(facade: &EntityFacade, original: &str, localized: &str) -> Result<(), Error> {
    SECURITY_CHECKS.with(|count| count.set(count.get() + 1));
    let adds = if crate::l10n::translation_adds_expression(original, localized) {
        true
    } else {
        // a key's template: any expression in it
        localized.contains("${") && !original.contains("${") && !original.chars().any(char::is_whitespace)
    };
    if !adds {
        return Ok(());
    }
    require_document_script(facade, "A translation that adds an expression to its original")
}

/// The record and field a stored script check names, or a general name.
fn stored_what(what: &str, kind: &str) -> String {
    let what = what.trim();
    if what.is_empty() {
        format!("A stored {kind}")
    } else {
        format!("The {kind} {what}")
    }
}

/// `what` is script that runs on the server as whoever reads the document: allowed with authorization disabled or
/// [`DOCUMENT_EXPRESSION_PERMISSION`].
fn require_document_script(facade: &EntityFacade, what: &str) -> Result<(), Error> {
    if authz_disabled() {
        return Ok(());
    }
    if without_authz(|| user_has_permission(facade, DOCUMENT_EXPRESSION_PERMISSION))? {
        return Ok(());
    }
    Err(crate::context::Error::of_kind(
        crate::context::ErrorKind::Unauthorized,
        format!(
            "{what} needs the {DOCUMENT_EXPRESSION_PERMISSION} permission{}",
            crate::user::withhold::permission_note(DOCUMENT_EXPRESSION_PERMISSION)
        ),
    )
    .into())
}

/// Active-only grants carry every-organization authority, even for a custom group. A separate Member
/// binding on the same grant limits it only if unconditional. Read both kinds in one uncached query.
pub(crate) fn protected_grants(facade: &EntityFacade, group: &str) -> Result<BTreeSet<String>, Error> {
    let rows = facade
        .find("moqui.security.ArtifactGrantScope")?
        .disable_authz()
        .eq("userGroupId", Value::string(group))
        .use_cache(false)
        .list()?;
    let mut active = BTreeSet::new();
    let mut member = BTreeSet::new();
    for row in rows.values() {
        let id = row_text(row, "artifactAuthzId");
        match row_text(row, "organizationScope").as_str() {
            "Active" if row_text(row, "authzTypeEnumId") != "AUTHZT_DENY" => {
                active.insert(id);
            }
            "Member" if row_text(row, "applyCond").is_empty() && row_text(row, "setApplyCond").is_empty() => {
                member.insert(id);
            }
            _ => {}
        }
    }
    active.retain(|id| !member.contains(id));
    Ok(active)
}

/// The effective privileged groups: the `user-facade` `authz` `privileged-groups` list (or the framework's default) joined with
/// every component's `privileged-group` element. Only a member of one changes its membership. Admin's access services read it to
/// mark a group and to answer a refusal with its reason before the EECA refuses the write.
pub(crate) fn privileged_groups() -> BTreeSet<String> {
    conf_ids("privileged-groups", "privileged-group", DEFAULT_PRIVILEGED_GROUPS)
}

/// The effective privileged groups of `factory`'s conf, as [`privileged_groups`] reads the current context's: for code
/// with a factory and no context entered (the operator socket's surface report).
pub(crate) fn privileged_groups_of(factory: &crate::context::ExecutionContextFactory) -> BTreeSet<String> {
    join_ids(
        factory.user_facade_attr("authz", "privileged-groups").as_deref(),
        DEFAULT_PRIVILEGED_GROUPS,
        &factory.authz_names("privileged-group"),
    )
}

/// The open memberships of the privileged groups ([`privileged_groups_of`]): each `(userGroupId, userId, username)`,
/// by group and then user, the username empty when the account row is gone. The role report lists them
/// (plans/archive/Sealed-Secrets.md §3.9).
///
/// A group or an account that cannot be read is logged and left out, and the rest are still listed.
///
/// # Errors
///
/// The factory has no database.
pub fn privileged_members(
    factory: &crate::context::ExecutionContextFactory,
) -> Result<Vec<(String, String, String)>, Error> {
    let facade = factory
        .entity()
        .ok_or_else(|| Error::new("the server has no database open"))?;
    let now = now_stamp();
    let mut found = Vec::new();
    // A group or account that cannot be read is logged and left out; the other groups and members are still listed.
    for group_id in privileged_groups_of(factory) {
        let members = match facade
            .find("moqui.security.UserGroupMember")
            .and_then(|find| find.eq("userGroupId", Value::string(&group_id)).list())
        {
            Ok(members) => members,
            Err(err) => {
                tracing::error!(error = %err, "the members of privileged group {group_id} could not be read");
                continue;
            }
        };
        for member in members.values() {
            if !grant_open(member.get("fromDate"), member.get("thruDate"), &now) {
                continue;
            }
            let user_id = row_text(member, "userId");
            let username = match facade
                .find("moqui.security.UserAccount")
                .and_then(|find| find.eq("userId", Value::string(&user_id)).one())
            {
                Ok(account) => account
                    .map(|account| row_text(&account, "username"))
                    .unwrap_or_default(),
                Err(err) => {
                    tracing::error!(error = %err, "the account of {user_id} in privileged group {group_id} could not be read");
                    String::new()
                }
            };
            found.push((group_id.clone(), user_id, username));
        }
    }
    found.sort();
    found.dedup();
    Ok(found)
}

/// The effective sealed permissions, as [`privileged_groups`]: only a holder of one grants it.
pub(crate) fn sealed_permissions() -> BTreeSet<String> {
    conf_ids("sealed-permissions", "sealed-permission", DEFAULT_SEALED_PERMISSIONS)
}

/// The ids of the current factory's conf: the `user-facade` `authz` attribute `attribute` (or `default_ids` when it is
/// empty or there is no current context) joined with the `name` of every `authz` child named `element`, which the
/// components add.
fn conf_ids(attribute: &str, element: &str, default_ids: &str) -> BTreeSet<String> {
    let (loaded, added) = ExecutionContext::with_current(|ctx| {
        let factory = ctx.factory();
        (
            factory.user_facade_attr("authz", attribute),
            factory.authz_names(element),
        )
    })
    .unwrap_or_default();
    join_ids(loaded.as_deref(), default_ids, &added)
}

/// The comma separated `listed` ids, or `default_ids` when `listed` is missing or empty, with every id of `added`.
fn join_ids(listed: Option<&str>, default_ids: &str, added: &[String]) -> BTreeSet<String> {
    let source = listed.filter(|text| !text.trim().is_empty()).unwrap_or(default_ids);
    source
        .split(',')
        .chain(added.iter().map(String::as_str))
        .map(str::trim)
        .filter(|id| !id.is_empty())
        .map(str::to_string)
        .collect()
}

fn authz_disabled() -> bool {
    ExecutionContext::with_current(|ctx| ctx.authz_disabled()).unwrap_or(false)
}

fn without_authz<T>(body: impl FnOnce() -> Result<T, Error>) -> Result<T, Error> {
    let guard = ExecutionContext::with_current(|ctx| ctx.disable_authz());
    let result = body();
    drop(guard);
    result
}

/// As Java's `isInGroupById`: everyone is in `ALL_USERS`, with no lookup and no user needed.
pub(super) fn user_in_group(facade: &EntityFacade, group_id: &str) -> Result<bool, Error> {
    if group_id == "ALL_USERS" {
        return Ok(true);
    }
    let Some(user_id) = current_account_id(facade)? else {
        return Ok(false);
    };
    let now = now_stamp();
    let rows = facade
        .find("moqui.security.UserGroupMember")?
        .eq("userId", Value::string(&user_id))
        .eq("userGroupId", Value::string(group_id))
        .list()?;
    Ok(rows
        .values()
        .iter()
        .any(|row| grant_open(row.get("fromDate"), row.get("thruDate"), &now)))
}

/// As Java's `hasPermissionById`, which reads the `UserPermissionCheck` view of the user's own memberships: a permission
/// granted to `ALL_USERS` counts only for a user with a `UserGroupMember` row for it.
pub(super) fn user_has_permission(facade: &EntityFacade, permission_id: &str) -> Result<bool, Error> {
    let Some(user_id) = current_account_id(facade)? else {
        return Ok(false);
    };
    // turned off for agents by the session's user (user/withhold.rs): not held for this login
    if crate::user::withhold::permission_withheld(&user_id, permission_id) {
        return Ok(false);
    }
    let now = now_stamp();
    let members = facade
        .find("moqui.security.UserGroupMember")?
        .eq("userId", Value::string(&user_id))
        .list()?;
    for member in members.values() {
        if !grant_open(member.get("fromDate"), member.get("thruDate"), &now) {
            continue;
        }
        let group_id = row_text(member, "userGroupId");
        if group_id.is_empty() {
            continue;
        }
        let grants = facade
            .find("moqui.security.UserGroupPermission")?
            .eq("userGroupId", Value::string(&group_id))
            .eq("userPermissionId", Value::string(permission_id))
            .list()?;
        if grants
            .values()
            .iter()
            .any(|row| grant_open(row.get("fromDate"), row.get("thruDate"), &now))
        {
            return Ok(true);
        }
    }
    Ok(false)
}

fn current_account_id(facade: &EntityFacade) -> Result<Option<String>, Error> {
    let Some(username) = crate::user::current_username().map_err(to_lib)? else {
        return Ok(None);
    };
    if username.is_empty() {
        return Ok(None);
    }
    let Some(account) = facade
        .find("moqui.security.UserAccount")?
        .eq("username", Value::string(username))
        .one()?
    else {
        return Ok(None);
    };
    let user_id = row_text(&account, "userId");
    if user_id.is_empty() {
        Ok(None)
    } else {
        Ok(Some(user_id))
    }
}

fn row_text(row: &EntityValue, field: &str) -> String {
    match row.get(field) {
        Some(value) if !value.is_null() => moqui_lib::object::to_plain_string(value),
        _ => String::new(),
    }
}

#[cfg(test)]
mod tests {
    use moqui_lib::object::Value;

    use super::{grant_not_ended, grant_open, join_ids, DEFAULT_SEALED_PERMISSIONS};

    #[test]
    fn the_listed_ids_or_the_defaults_are_joined_with_every_added_id() {
        let added = ["APP_ADMIN".to_string(), " APP_BACKUP ".to_string()];
        let ids = join_ids(None, "ADMIN,ADMIN_ADV", &added);
        assert_eq!(
            ids.into_iter().collect::<Vec<_>>(),
            ["ADMIN", "ADMIN_ADV", "APP_ADMIN", "APP_BACKUP"]
        );
        // an attribute a component still sets replaces the defaults, as before; the added ids still apply
        let ids = join_ids(Some("X"), "ADMIN,ADMIN_ADV", &added);
        assert_eq!(ids.into_iter().collect::<Vec<_>>(), ["APP_ADMIN", "APP_BACKUP", "X"]);
        assert_eq!(
            join_ids(Some(" "), "ADMIN", &[]).into_iter().collect::<Vec<_>>(),
            ["ADMIN"]
        );
    }

    #[test]
    fn the_framework_seals_the_admin_grants_that_widen_access() {
        let sealed = join_ids(None, DEFAULT_SEALED_PERMISSIONS, &[]);
        for permission in [
            "ADMIN_IDENTITY_GLOBAL",
            "ADMIN_ACCESS_MANAGE",
            "ADMIN_BACKUP_DOWNLOAD",
            "ADMIN_CONSTITUTION_GLOBAL",
            // the CI's runner pools: a pool's runners run any job sent to it, its secrets among them
            "GIT_CI_ADMIN",
            // the listeners turned on and off: it can close every way in (plans/archive/Runtime-Config.md §3.6)
            "LISTENER_CONTROL",
        ] {
            assert!(sealed.contains(permission), "{permission}");
        }
    }

    /// The defaults are the fallback copy of `MoquiDefaultConf.xml`'s `user-facade/authz` lists, used when a conf has
    /// none: they are the same ids, so a permission the conf seals is sealed without it too.
    #[test]
    fn the_defaults_are_the_framework_confs_lists() {
        let conf = std::path::PathBuf::from(env!("CARGO_MANIFEST_DIR"))
            .join("../../runtime/components/base/framework/conf/MoquiDefaultConf.xml");
        let root = moqui_lib::node::MNode::parse_file(&conf).unwrap();
        let authz = root
            .first_named("user-facade")
            .and_then(|user| user.first_named("authz"))
            .expect("user-facade/authz");
        for (attribute, defaults) in [
            ("sealed-permissions", DEFAULT_SEALED_PERMISSIONS),
            ("privileged-groups", super::DEFAULT_PRIVILEGED_GROUPS),
        ] {
            let listed = authz.attribute(attribute).unwrap_or_default();
            assert_eq!(
                join_ids(None, defaults, &[]),
                join_ids(Some(&listed), "", &[]),
                "{attribute}"
            );
        }
    }

    #[test]
    fn grant_periods_require_a_start_and_exclude_the_end() {
        let at = |millis: i64| moqui_lib::object::basic_convert(&Value::I64(millis), "Timestamp").value;
        let now = at(2_000);
        assert!(!grant_open(None, None, &now));
        assert!(!grant_open(Some(&Value::Null), Some(&Value::Null), &now));
        assert!(grant_open(Some(&at(1_000)), Some(&at(3_000)), &now));
        assert!(!grant_open(Some(&at(3_000)), None, &now), "not started");
        assert!(!grant_open(None, Some(&at(1_000)), &now), "ended");
        assert!(grant_open(Some(&now), None, &now), "starts now");
        assert!(!grant_open(Some(&at(1_000)), Some(&now), &now), "ended exactly now");
        assert!(!grant_not_ended(Some(&now), &now));
        assert!(grant_not_ended(Some(&at(3_000)), &now));
    }
}
