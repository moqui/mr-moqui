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

//! What a user turned off for agents in Assist settings, and what the user holds to turn off
//! (plans: assist agent security granularity, phase 1).
//!
//! A user's `moqui.agent.AgentUserWithhold` rows ([`load_withheld`]) narrow a run on the drawer or terminal: the run
//! sets them on its session ([`set_withheld`]) right after its login. Then for the rest of that login
//! - the artifact checks leave out the allow and always-allow records of a withheld artifact group and keep every deny
//!   (`authz.rs` `user_checks`), so narrowing never widens what the user may do; a refusal that the narrowing made says
//!   so ([`turned_off`]);
//! - [`super::has_permission`] and [`super::user_has_permission`] for the session's user are false for a withheld
//!   permission, as is the service security checks' own copy (`service/security_checks.rs`).
//!
//! Tools are withheld by moqui-llm, which reads [`Withheld::tools`]; core does not read them. The agent's role group
//! ([`super::group_permits`]) is not narrowed: it bounds the agent, not the user.
//!
//! [`held_permissions`], [`held_authorizations`] and [`granting_groups`] list what a user holds and what would grant an
//! artifact, read with authorization disabled, for the Assist settings and the agent's discovery.

use std::collections::{BTreeMap, BTreeSet};
use std::sync::Arc;

use moqui_lib::object::Value;

use super::authz::{action_enum, pattern_matches};
use super::login::{entity_facade, now_effective_value};
use super::session::{current_user_id, with_session};
use crate::context::{Error, ExecutionContext};
use crate::entity::{EntityFacade, EntityValue};

/// The entity of a user's withheld items.
pub const WITHHOLD_ENTITY: &str = "moqui.agent.AgentUserWithhold";
/// `withholdTypeEnumId` of a withheld permission: `withholdId` is a `userPermissionId`.
pub const AWT_PERMISSION: &str = "AWT_PERMISSION";
/// `withholdTypeEnumId` of a withheld artifact group: `withholdId` is an `artifactGroupId`.
pub const AWT_ARTIFACT_GROUP: &str = "AWT_ARTIFACT_GROUP";
/// `withholdTypeEnumId` of a withheld tool: `withholdId` is the tool's name.
pub const AWT_TOOL: &str = "AWT_TOOL";

/// A permission that is never withheld, since it restricts rather than grants: turning it off would widen what the
/// user may do. [`held_permissions`] leaves it out and [`super::has_permission`] answers it as held. They are the
/// framework's [`super::EXTERNAL_USER`] and [`super::GUARDED_ACCOUNT`], and Mantle's `PROJECT_CLIENT` (a client contact,
/// who sees only its client projects' part of the project, communication and time services and of the apps over them, such
/// as IronStone BOSS).
pub const NEVER_WITHHELD: &[&str] = &[super::EXTERNAL_USER, super::GUARDED_ACCOUNT, "PROJECT_CLIENT"];

const AUTHZT_DENY: &str = "AUTHZT_DENY";
const AUTHZT_ALLOW: &str = "AUTHZT_ALLOW";
const AUTHZT_ALWAYS: &str = "AUTHZT_ALWAYS";
const AUTHZA_ALL: &str = "AUTHZA_ALL";

/// What a user turned off for agents.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Withheld {
    /// `userPermissionId`s that the user's permission checks answer as not held.
    pub permissions: BTreeSet<String>,
    /// `artifactGroupId`s whose allow and always-allow records do not count for the user.
    pub artifact_groups: BTreeSet<String>,
    /// Tool names the agent is not offered and may not call. Read by moqui-llm only; [`set_withheld`] ignores them.
    pub tools: BTreeSet<String>,
}

impl Withheld {
    /// Whether nothing is withheld.
    pub fn is_empty(&self) -> bool {
        self.permissions.is_empty() && self.artifact_groups.is_empty() && self.tools.is_empty()
    }
}

/// Narrow the logged-in user's authority on this context's session by `withheld`, or lift the narrowing with `None`.
/// The user's cached artifact checks are dropped, so the next decision reads them narrowed.
///
/// To narrow an agent step: log the user in, then set the run's origin with the narrowing on it,
/// `ec.set_agent_origin(Some(AgentOrigin { agent_id, run_id, withheld: Some(Arc::new(load_withheld(user_id)?)) }))`,
/// which sets both ([`crate::context::ExecutionContext::set_agent_origin`]); this function sets the narrowing alone.
/// [`scoped_withheld`] sets or lifts it until its guard drops, for a context that must work with the user's full
/// authority for a while (an MCP call, a request).
///
/// - Set it after the login, with nothing on the artifact stack: a frame already there keeps the authorization it was
///   decided with, which a frame above may inherit. With frames on the stack it is set anyway and an error logged.
/// - It belongs to the session's user on this context. No other user is narrowed by it, and an internal login of the user
///   later on the context, or in a scope of its own (`runAsSystem`, `runAsLogin`), is as narrow, also after a logout or
///   another user's login ([`super::session::set_user`]). A sign-in with a credential (a password, a key, an identity
///   provider) after either is whole.
/// - A shared device's display account (`enter_device`, `leave_device`) and the end of a scoped key's hold
///   (`release_scoped_hold`) drop it. A step of an agent run signs its user in again, narrowed, after a tool whose service
///   left another user or no narrowing there.
/// - The async and queued work of the context carries it (in its agent origin, or an origin of its own,
///   [`crate::context::AgentOrigin::narrowing_only`]), and the worker's context sets it again after its login; what
///   narrowed users the context worked for before goes with it too. A context the caller makes itself (a parallel tool
///   call) is narrowed by setting the same origin on it, with the narrowing, after its login, and the scope of
///   `ec.artifactExecution.runAsLogin` is so too, whoever is signed in there.
pub fn set_withheld(withheld: Option<Arc<Withheld>>) {
    ExecutionContext::with_current(|ec| narrow_context(ec, withheld));
}

/// [`set_withheld`] on `context`, which [`ExecutionContext::set_agent_origin`] shares: an error is logged when frames
/// are already on its artifact stack, and an empty narrowing is none.
pub(crate) fn narrow_context(context: &ExecutionContext, withheld: Option<Arc<Withheld>>) {
    let stacked = context.artifact_stack_frames().len();
    if stacked > 0 && withheld.is_some() {
        tracing::error!(
            frames = stacked,
            "the agent narrowing is set with frames on the artifact stack; they keep the authorization they had"
        );
    }
    let mut session = context.session();
    set_floored(&mut session.authz, withheld);
    session.authz.checks = None;
}

/// Set `authz`'s narrowing to `withheld` with the permissions of its narrow credential's floor added, so no narrowing
/// set later widens past what the request's own sign-in holds, and note which permissions only the floor added
/// ([`drop_credential_floor`] takes those back).
fn set_floored(authz: &mut super::session::AuthzCache, withheld: Option<Arc<Withheld>>) {
    let Some(floor) = authz.floor.clone().filter(|floor| !floor.permissions.is_empty()) else {
        authz.withheld = withheld.filter(|held| !held.is_empty());
        return;
    };
    let mut merged = withheld.as_deref().cloned().unwrap_or_default();
    let added: BTreeSet<String> = floor.permissions.difference(&merged.permissions).cloned().collect();
    if added.is_empty() {
        authz.withheld = withheld.filter(|held| !held.is_empty());
        return;
    }
    merged.permissions.extend(added.iter().cloned());
    authz.floor_added.extend(added);
    authz.withheld = Some(Arc::new(merged));
}

/// What a sign-in by a narrow credential of `scope` withholds: every sealed permission but the scope's own
/// ([`super::signin_core::NARROW_ALLOWED`]).
pub fn credential_floor(scope: &str) -> Withheld {
    let permissions: BTreeSet<String> = crate::service::sealed_permissions()
        .into_iter()
        .filter(|permission| !super::signin_core::narrow_allows(scope, permission))
        .collect();
    Withheld {
        permissions,
        ..Withheld::default()
    }
}

/// Narrow this context's session after a sign-in by a narrow credential of `scope` (an app password taken for one route,
/// an access token, a key made for one service; plans/archive/Sealed-Secrets.md §3.6 "Credential scope"): every sealed
/// permission but the scope's own ([`super::signin_core::NARROW_ALLOWED`]) is withheld, as a floor that later
/// narrowings keep, so the async, queued and agent work the request starts carries the scope too
/// ([`crate::context::AgentOrigin::narrowing_only`]). The request's own checks refuse those permissions already
/// ([`super::signin_core::sealed_permission_allowed`]).
pub(crate) fn set_credential_floor(scope: &str) {
    ExecutionContext::with_current(|ec| apply_credential_floor(ec, scope));
}

/// [`set_credential_floor`] on `context`: for a worker's context that the work of a narrow credential's request runs
/// on ([`crate::context::AgentOrigin::floor_scope`], set again after the worker's login) and an agent run's step.
pub(crate) fn apply_credential_floor(context: &ExecutionContext, scope: &str) {
    if scope.is_empty() {
        return;
    }
    let floor = Arc::new(credential_floor(scope));
    let mut session = context.session();
    session.authz.floor = Some(floor);
    session.authz.floor_scope = Some(scope.to_string());
    let withheld = session.authz.withheld.take();
    set_floored(&mut session.authz, withheld);
    session.authz.checks = None;
}

/// Narrow this context's session, after its login, as the one that asked for its work was: by what the user turned off
/// for agents (`withheld`) and by the scope of the narrow credential it signed in by (`floor_scope`), each where given.
pub fn set_narrowing(withheld: Option<Arc<Withheld>>, floor_scope: Option<&str>) {
    set_credential_floor(floor_scope.unwrap_or_default());
    if withheld.is_some() {
        set_withheld(withheld);
    }
}

/// The scope of the narrow credential whose floor this context's session keeps ([`set_credential_floor`]), carried
/// with its async, queued and agent work.
pub fn floor_scope() -> Option<String> {
    with_session(|session| session.authz.floor_scope.clone())
}

/// Whether the user acts by a narrow credential here: their own sign-in of this request
/// ([`super::session::narrow_credential`]), or one whose scope this context keeps ([`floor_scope`]: the work of that
/// request, and an internal login of its user). For what a user has only by a credential that is whole, though no sealed
/// permission guards it: a general administrator's view of every limited custom field.
#[must_use]
pub fn acts_by_narrow_credential() -> bool {
    super::session::narrow_credential() || floor_scope().is_some()
}

/// Drop this context's credential floor: a sign-in that proved the password (and its factor) holds the user's full
/// authority again (plans/archive/Sealed-Secrets.md §3.6). The permissions only the floor withheld are given back; what the
/// user turned off for agents stays withheld.
pub(crate) fn drop_credential_floor() {
    with_session(|session| {
        if session.authz.floor.is_none() {
            return;
        }
        let added = std::mem::take(&mut session.authz.floor_added);
        session.authz.floor = None;
        session.authz.floor_scope = None;
        if let Some(withheld) = session.authz.withheld.take() {
            let mut kept = (*withheld).clone();
            kept.permissions.retain(|permission| !added.contains(permission));
            session.authz.withheld = (!kept.is_empty()).then(|| Arc::new(kept));
        }
        session.authz.checks = None;
    });
}

/// The narrowing [`set_withheld`] put on this context's session, if any.
pub fn withheld() -> Option<Arc<Withheld>> {
    with_session(|session| session.authz.withheld.clone())
}

/// Whose agent's work this context does: the id of the agent of its run ([`ExecutionContext::agent_origin`]), or `_NA_`
/// where the user's session is narrowed by what they turned off for agents and no run is named (work that carries only
/// the narrowing, [`crate::context::AgentOrigin::narrowing_only`]). None for a person's own work, which a narrow credential
/// (an access token) alone does not change.
#[must_use]
pub fn agent_at_work() -> Option<String> {
    if let Some(origin) = ExecutionContext::with_current(ExecutionContext::agent_origin).flatten() {
        return Some(origin.agent_id);
    }
    let withheld = withheld()?;
    let floor = with_session(|session| session.authz.floor.clone());
    let by_credential = |permission: &String| {
        floor
            .as_ref()
            .is_some_and(|floor| floor.permissions.contains(permission))
    };
    let turned_off = !withheld.artifact_groups.is_empty()
        || !withheld.tools.is_empty()
        || !withheld.permissions.iter().all(by_credential);
    turned_off.then(|| "_NA_".to_string())
}

/// [`set_withheld`] until the guard drops, which puts back the narrowing the session had (on the same context, even
/// when another is current then). `None` lifts the narrowing for the scope.
pub fn scoped_withheld(withheld: Option<Arc<Withheld>>) -> WithheldGuard {
    let previous = self::withheld();
    set_withheld(withheld);
    let context = ExecutionContext::with_current(ExecutionContext::handle);
    let depth = context
        .as_ref()
        .map_or(0, |context| context.artifact_stack_frames().len());
    WithheldGuard {
        previous,
        context,
        depth,
    }
}

/// Puts back the session's narrowing when dropped ([`scoped_withheld`]). Drop it where it was made: frames pushed in
/// the scope and still on the stack keep the authorization of the scope's narrowing (an error is logged).
#[must_use = "the narrowing is put back when the guard drops"]
pub struct WithheldGuard {
    previous: Option<Arc<Withheld>>,
    context: Option<ExecutionContext>,
    depth: usize,
}

impl Drop for WithheldGuard {
    fn drop(&mut self) {
        let Some(context) = &self.context else {
            return;
        };
        let stacked = context.artifact_stack_frames().len();
        if stacked > self.depth {
            tracing::error!(
                frames = stacked,
                at_scope = self.depth,
                "the agent narrowing's scope ends with frames of the scope on the artifact stack; they keep its authorization"
            );
        }
        let mut session = context.session();
        // the floor a narrow sign-in set in the scope stays
        let previous = self.previous.take();
        set_floored(&mut session.authz, previous);
        session.authz.checks = None;
    }
}

/// Whether `user_permission_id` is withheld for `user_id`: the session is narrowed, and `user_id` is its user.
pub(crate) fn permission_withheld(user_id: &str, user_permission_id: &str) -> bool {
    let Some(withheld) = withheld() else {
        return false;
    };
    if !withheld.permissions.contains(user_permission_id) || NEVER_WITHHELD.contains(&user_permission_id) {
        return false;
    }
    current_user_id()
        .ok()
        .flatten()
        .is_some_and(|current| current == user_id)
}

/// Whether the groups of `user_id` grant `user_permission_id` now, as [`super::user_has_permission`] reads them,
/// whatever the user turned off for agents: for what decides which agents a person is offered, not what one may do for
/// them. A run signs its user in narrowed, so by the narrowed answer an agent offered to them would start and then end.
///
/// # Errors
///
/// Returns an error when the rows cannot be read.
pub fn granted_whatever_withheld(user_id: &str, user_permission_id: &str) -> Result<bool, Error> {
    if user_id.is_empty() || !super::preference::user_granted(user_id, user_permission_id, &now_effective_value())? {
        return Ok(false);
    }
    // the agent permissions are never held by a user the models are refused to, as there
    Ok(!super::AGENT_PERMISSIONS.contains(&user_permission_id)
        || !super::models_refused(user_id, super::ModelUse::Agent))
}

/// The clause a refusal adds when the user turned off what it needed: `what` names it ("the permission X").
pub fn turned_off(what: &str) -> String {
    format!("the user turned off {what} for agents in Assist settings")
}

/// `": the user turned off the permission X …"` when the session's user withheld `user_permission_id`, else empty: for
/// a refusal of a permission check.
pub(crate) fn permission_note(user_permission_id: &str) -> String {
    let user = current_user_id().ok().flatten().unwrap_or_default();
    if user.is_empty() || !permission_withheld(&user, user_permission_id) {
        return String::new();
    }
    format!(": {}", turned_off(&format!("the permission {user_permission_id}")))
}

/// An artifact group as a refusal names it: the authorization and its description, or its id when it has none.
pub(crate) fn artifact_group_label(artifact_group_id: &str) -> String {
    let description = without_authz(|facade| {
        Ok(facade
            .find("moqui.security.ArtifactGroup")?
            .eq("artifactGroupId", Value::string(artifact_group_id))
            .use_cache(true)
            .one()?
            .map(|row| text(&row, "description")))
    });
    match description {
        Ok(Some(description)) if !description.is_empty() => format!("the authorization \"{description}\""),
        Ok(_) => format!("the authorization {artifact_group_id}"),
        Err(err) => {
            tracing::debug!(error = %err, artifact_group_id, "artifact group description not read");
            format!("the authorization {artifact_group_id}")
        }
    }
}

/// `user_id`'s `AgentUserWithhold` rows, by type. A row of an unknown type is logged and left out.
///
/// # Errors
///
/// Returns an error when the rows cannot be read.
pub fn load_withheld(user_id: &str) -> Result<Withheld, Error> {
    let mut withheld = Withheld::default();
    if user_id.is_empty() {
        return Ok(withheld);
    }
    let rows = without_authz(|facade| {
        Ok(facade
            .find(WITHHOLD_ENTITY)?
            .eq("userId", Value::string(user_id))
            .list()?
            .values()
            .to_vec())
    })?;
    for row in &rows {
        let id = text(row, "withholdId");
        if id.is_empty() {
            continue;
        }
        match text(row, "withholdTypeEnumId").as_str() {
            AWT_PERMISSION => {
                withheld.permissions.insert(id);
            }
            AWT_ARTIFACT_GROUP => {
                withheld.artifact_groups.insert(id);
            }
            AWT_TOOL => {
                withheld.tools.insert(id);
            }
            other => tracing::error!(user_id, withhold_type = other, withhold_id = %id, "unknown agent withhold type"),
        }
    }
    Ok(withheld)
}

/// A user group, with its description.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct GroupRef {
    pub user_group_id: String,
    pub description: String,
}

/// The capability bundle that carries a permission (`CapabilityBundlePermission`): its user group, the bundle's app and
/// description, and the permission's kind (`CpkView`, `CpkEdit`, `CpkExport`, `CpkSensitive`).
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct PermissionBundle {
    pub user_group_id: String,
    pub app_name: String,
    pub description: String,
    pub kind_enum_id: String,
}

/// A permission a user holds: its description, the groups that grant it, and the first of their capability bundles
/// that carries it, for a label.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct HeldPermission {
    pub id: String,
    pub description: String,
    pub groups: Vec<GroupRef>,
    pub bundle: Option<PermissionBundle>,
}

/// The permissions `user_id` holds at the effective time (`ec.user.nowTimestamp`): open `UserGroupMember` → open
/// `UserGroupPermission` → `UserPermission`, in id order, read as [`super::user_has_permission`] reads them (exclusive
/// end, a grant to `ALL_USERS` only with a membership row), so everything it counts is listed.
/// [`NEVER_WITHHELD`] is left out, and [`super::AGENT_PERMISSIONS`] for a user the models are refused to. Read with
/// authorization disabled; a group whose grants cannot be read is logged and left out.
///
/// # Errors
///
/// Returns an error when the memberships cannot be read.
pub fn held_permissions(user_id: &str) -> Result<Vec<HeldPermission>, Error> {
    if user_id.is_empty() {
        return Ok(Vec::new());
    }
    let no_agents = super::models_refused(user_id, super::ModelUse::Agent);
    without_authz(|facade| {
        let now = now_effective_value();
        let mut granted: BTreeMap<String, BTreeSet<String>> = BTreeMap::new();
        for group in member_groups(facade, user_id, &now)? {
            let grants = facade
                .find("moqui.security.UserGroupPermission")?
                .eq("userGroupId", Value::string(&group))
                .use_cache(true)
                .list();
            let grants = match grants {
                Ok(grants) => grants,
                Err(err) => {
                    tracing::error!(error = %err, user_group_id = %group, "group permissions not read; left out");
                    continue;
                }
            };
            let open = |row: &&EntityValue| super::authz::membership_open(row, &now);
            for grant in grants.values().iter().filter(open) {
                let id = text(grant, "userPermissionId");
                if id.is_empty() || NEVER_WITHHELD.contains(&id.as_str()) {
                    continue;
                }
                if no_agents && super::AGENT_PERMISSIONS.contains(&id.as_str()) {
                    continue;
                }
                granted.entry(id).or_default().insert(group.clone());
            }
        }
        let mut held = Vec::with_capacity(granted.len());
        for (id, groups) in granted {
            let description = described(facade, "moqui.security.UserPermission", "userPermissionId", &id);
            let bundle = groups.iter().find_map(|group| bundle_of(facade, group, &id));
            held.push(HeldPermission {
                groups: groups.iter().map(|group| group_ref(facade, group)).collect(),
                id,
                description,
                bundle,
            });
        }
        Ok(held)
    })
}

/// One authorization record of a held artifact group: its type (`AUTHZT_ALLOW`, `AUTHZT_ALWAYS`, `AUTHZT_DENY`), its
/// action (`AUTHZA_VIEW`, … `AUTHZA_ALL`) and the user group it is for.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct TypeAction {
    pub authz_type: String,
    pub action: String,
    pub user_group_id: String,
}

/// A member of an artifact group: the artifact's type and name (a regular expression when `name_is_pattern`), and
/// whether the artifacts under it inherit the authorization.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct GroupMember {
    pub artifact_type: String,
    pub artifact_name: String,
    pub name_is_pattern: bool,
    pub inherit_authz: bool,
}

/// An artifact group a user is authorized through: its description, the authorization records of the user's groups on
/// it, those groups, and its members. `deny` is true when every record is a deny: nothing there grants, so there is
/// nothing to turn off, and a deny is never withheld. A group with both allows and denies has `deny` false; withholding
/// it drops the allows and keeps the denies.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct HeldAuthz {
    pub artifact_group_id: String,
    pub description: String,
    pub types_actions: Vec<TypeAction>,
    pub groups: Vec<GroupRef>,
    pub members: Vec<GroupMember>,
    pub deny: bool,
}

/// The artifact groups `user_id` is authorized through now: the `ArtifactAuthz` records of `ALL_USERS` and of each
/// group the user has an open membership in, grouped by artifact group, in id order, as authorization reads them. Read
/// with authorization disabled; a group whose records cannot be read is logged and left out.
///
/// # Errors
///
/// Returns an error when the memberships or records cannot be read.
pub fn held_authorizations(user_id: &str) -> Result<Vec<HeldAuthz>, Error> {
    let groups = super::user_group_ids(Some(user_id))?;
    without_authz(|facade| {
        let mut records: BTreeMap<String, Vec<TypeAction>> = BTreeMap::new();
        for group in &groups {
            let rows = facade
                .find("moqui.security.ArtifactAuthz")?
                .eq("userGroupId", Value::string(group))
                .use_cache(true)
                .list();
            let rows = match rows {
                Ok(rows) => rows,
                Err(err) => {
                    tracing::error!(error = %err, user_group_id = %group, "group authorizations not read; left out");
                    continue;
                }
            };
            for row in rows.values() {
                let artifact_group_id = text(row, "artifactGroupId");
                if artifact_group_id.is_empty() {
                    continue;
                }
                records.entry(artifact_group_id).or_default().push(TypeAction {
                    authz_type: text(row, "authzTypeEnumId"),
                    action: text(row, "authzActionEnumId"),
                    user_group_id: group.clone(),
                });
            }
        }
        let mut held = Vec::with_capacity(records.len());
        for (artifact_group_id, types_actions) in records {
            let description = described(
                facade,
                "moqui.security.ArtifactGroup",
                "artifactGroupId",
                &artifact_group_id,
            );
            let members = match group_members(facade, &artifact_group_id) {
                Ok(members) => members,
                Err(err) => {
                    tracing::error!(error = %err, artifact_group_id = %artifact_group_id, "artifact group members not read");
                    Vec::new()
                }
            };
            let user_groups: BTreeSet<&String> = types_actions.iter().map(|record| &record.user_group_id).collect();
            held.push(HeldAuthz {
                groups: user_groups.into_iter().map(|group| group_ref(facade, group)).collect(),
                deny: types_actions.iter().all(|record| record.authz_type == AUTHZT_DENY),
                artifact_group_id,
                description,
                types_actions,
                members,
            });
        }
        Ok(held)
    })
}

/// An artifact group that would grant an artifact, with the user groups allowed on it. `conditional` is true when it
/// grants only under a condition: each matching member has a `filterMap` (the request's parameters decide), or each
/// allowing record has an authorization service (the service decides for the user).
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct ArtifactGroupRef {
    pub artifact_group_id: String,
    pub description: String,
    pub user_groups: Vec<String>,
    pub conditional: bool,
    /// A matching member passes the grant to the artifacts under it (`inheritAuthz`): only such a group grants what is
    /// below the artifact it names.
    pub inherits: bool,
}

/// The artifact groups that would grant `action` on an artifact: those with a member of `artifact_type` whose name is
/// `name` or a pattern that matches it, and an allow or always-allow record of some user group for `action` or for
/// all, in id order. Only the artifact's own members count, not an inheritable grant of an artifact above it. A group
/// that grants only under a condition is marked [`ArtifactGroupRef::conditional`]. What a refusal or discovery names
/// as "what grants it"; read through the entity cache with authorization disabled. A member whose pattern does not
/// evaluate, and a group whose records cannot be read, are logged and passed over.
///
/// # Errors
///
/// Returns an error when the members or records cannot be read.
pub fn granting_groups(artifact_type: &str, name: &str, action: &str) -> Result<Vec<ArtifactGroupRef>, Error> {
    let action_id = action_enum(action);
    without_authz(|facade| {
        let members = facade
            .find("moqui.security.ArtifactGroupMember")?
            .eq("artifactTypeEnumId", Value::string(artifact_type))
            .use_cache(true)
            .list()?;
        // each matching group: whether a matching member of it has no filterMap, and whether one inherits
        let mut candidates: BTreeMap<String, (bool, bool)> = BTreeMap::new();
        for member in members.values() {
            let pattern = text(member, "artifactName");
            let matches = if text(member, "nameIsPattern") == "Y" {
                pattern_matches(&pattern, name).unwrap_or_else(|err| {
                    tracing::error!(error = %err, "artifact group member pattern did not evaluate");
                    false
                })
            } else {
                pattern == name
            };
            if matches {
                let unconditional = text(member, "filterMap").is_empty();
                let inherits = text(member, "inheritAuthz") == "Y";
                let entry = candidates
                    .entry(text(member, "artifactGroupId"))
                    .or_insert((false, false));
                entry.0 |= unconditional;
                entry.1 |= inherits;
            }
        }
        let mut found = Vec::new();
        for (artifact_group_id, (member_unconditional, inherits)) in candidates {
            if artifact_group_id.is_empty() {
                continue;
            }
            let records = facade
                .find("moqui.security.ArtifactAuthz")?
                .eq("artifactGroupId", Value::string(&artifact_group_id))
                .use_cache(true)
                .list();
            let records = match records {
                Ok(records) => records,
                Err(err) => {
                    tracing::error!(error = %err, artifact_group_id = %artifact_group_id, "artifact group records not read; left out");
                    continue;
                }
            };
            let allowing: Vec<&EntityValue> = records
                .values()
                .iter()
                .filter(|row| matches!(text(row, "authzTypeEnumId").as_str(), AUTHZT_ALLOW | AUTHZT_ALWAYS))
                .filter(|row| {
                    let record_action = text(row, "authzActionEnumId");
                    record_action == AUTHZA_ALL || record_action == action_id
                })
                .filter(|row| !text(row, "userGroupId").is_empty())
                .collect();
            if allowing.is_empty() {
                continue;
            }
            let record_unconditional = allowing.iter().any(|row| text(row, "authzServiceName").is_empty());
            let user_groups: BTreeSet<String> = allowing.iter().map(|row| text(row, "userGroupId")).collect();
            found.push(ArtifactGroupRef {
                description: described(
                    facade,
                    "moqui.security.ArtifactGroup",
                    "artifactGroupId",
                    &artifact_group_id,
                ),
                artifact_group_id,
                user_groups: user_groups.into_iter().collect(),
                conditional: !(member_unconditional && record_unconditional),
                inherits,
            });
        }
        Ok(found)
    })
}

/// The groups `user_id` has a membership in at `now`, with an exclusive end as [`super::user_has_permission`] reads them,
/// in id order.
fn member_groups(facade: &EntityFacade, user_id: &str, now: &Value) -> Result<BTreeSet<String>, Error> {
    let rows = facade
        .find("moqui.security.UserGroupMember")?
        .eq("userId", Value::string(user_id))
        .use_cache(true)
        .list()?;
    Ok(rows
        .values()
        .iter()
        .filter(|row| super::authz::membership_open(row, now))
        .map(|row| text(row, "userGroupId"))
        .filter(|group| !group.is_empty())
        .collect())
}

fn group_members(facade: &EntityFacade, artifact_group_id: &str) -> Result<Vec<GroupMember>, Error> {
    let rows = facade
        .find("moqui.security.ArtifactGroupMember")?
        .eq("artifactGroupId", Value::string(artifact_group_id))
        .use_cache(true)
        .list()?;
    Ok(rows
        .values()
        .iter()
        .map(|row| GroupMember {
            artifact_type: text(row, "artifactTypeEnumId"),
            artifact_name: text(row, "artifactName"),
            name_is_pattern: text(row, "nameIsPattern") == "Y",
            inherit_authz: text(row, "inheritAuthz") == "Y",
        })
        .collect())
}

/// The capability bundle of `user_group_id` when it carries `user_permission_id` and is not disabled.
fn bundle_of(facade: &EntityFacade, user_group_id: &str, user_permission_id: &str) -> Option<PermissionBundle> {
    let read = || -> Result<Option<PermissionBundle>, Error> {
        let Some(carried) = facade
            .find("moqui.security.CapabilityBundlePermission")?
            .eq("userGroupId", Value::string(user_group_id))
            .eq("userPermissionId", Value::string(user_permission_id))
            .use_cache(true)
            .one()?
        else {
            return Ok(None);
        };
        let Some(bundle) = facade
            .find("moqui.security.CapabilityBundle")?
            .eq("userGroupId", Value::string(user_group_id))
            .use_cache(true)
            .one()?
        else {
            return Ok(None);
        };
        if text(&bundle, "disabled") == "Y" {
            return Ok(None);
        }
        Ok(Some(PermissionBundle {
            user_group_id: user_group_id.to_string(),
            app_name: text(&bundle, "appName"),
            description: text(&bundle, "description"),
            kind_enum_id: text(&carried, "capabilityKindEnumId"),
        }))
    };
    read().unwrap_or_else(|err| {
        tracing::error!(error = %err, user_group_id, user_permission_id, "capability bundle not read");
        None
    })
}

fn group_ref(facade: &EntityFacade, user_group_id: &str) -> GroupRef {
    GroupRef {
        user_group_id: user_group_id.to_string(),
        description: described(facade, "moqui.security.UserGroup", "userGroupId", user_group_id),
    }
}

/// The `description` of the row of `entity` whose single key `key` is `id`; empty when there is none, and logged and
/// empty when it cannot be read, so one label does not fail a list.
fn described(facade: &EntityFacade, entity: &str, key: &str, id: &str) -> String {
    let read = || -> Result<String, Error> {
        Ok(facade
            .find(entity)?
            .eq(key, Value::string(id))
            .use_cache(true)
            .one()?
            .map(|row| text(&row, "description"))
            .unwrap_or_default())
    };
    read().unwrap_or_else(|err| {
        tracing::error!(error = %err, entity, id, "description not read");
        String::new()
    })
}

fn without_authz<T>(body: impl FnOnce(&EntityFacade) -> Result<T, Error>) -> Result<T, Error> {
    let facade = entity_facade()?;
    let _authz = ExecutionContext::with_current(ExecutionContext::disable_authz);
    body(&facade)
}

fn text(row: &EntityValue, field: &str) -> String {
    match row.get(field) {
        Some(Value::String(value)) => value.clone(),
        Some(other) if !other.is_null() => moqui_lib::object::to_plain_string(other),
        _ => String::new(),
    }
}

#[cfg(test)]
#[path = "withhold_tests.rs"]
mod tests;
