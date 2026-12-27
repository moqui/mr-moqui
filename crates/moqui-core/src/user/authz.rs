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

//! Artifact authorization, ported from `ArtifactExecutionFacadeImpl.isPermitted`.
//!
//! The artifact stack carries each frame's [`AuthInfo`]. A new frame is decided against its
//! parent frame: an inheritable allow on the parent covers it, an always-allow skips every
//! check, and a deny anywhere on the stack stops a plain allow. The checks for a user's groups
//! are read once and kept for the current user, as Java's UserInfo caches them.

use std::collections::{BTreeMap, HashMap, HashSet};
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::Arc;

use moqui_lib::object::Value;

use super::login::{entity_facade, now_millis};
use super::session::{current_user_id, with_session, AuthzCache, TarpitCheck};
use crate::context::{Error, ExecutionContext};
use crate::entity::{EntityFacade, EntityValue};

const AUTHZT_ALWAYS: &str = "AUTHZT_ALWAYS";
const AUTHZT_DENY: &str = "AUTHZT_DENY";
const AUTHZT_ALLOW: &str = "AUTHZT_ALLOW";
const AUTHZA_ALL: &str = "AUTHZA_ALL";
const AUTHZA_VIEW: &str = "AUTHZA_VIEW";
const AT_ENTITY: &str = "AT_ENTITY";
const MEMBERSHIP: &str = "moqui.security.UserGroupMember";

/// Bumped when authorization tables change, to refresh membership, tarpit and filter caches.
static AUTHZ_GENERATION: AtomicU64 = AtomicU64::new(0);

/// Moved with [`AUTHZ_GENERATION`] when the memberships themselves may have changed: the checks kept across the write
/// are then of other groups, or need the new dates ([`note_written_memberships`]).
static MEMBERSHIP_WRITES: AtomicU64 = AtomicU64::new(0);

/// Moved with [`AUTHZ_GENERATION`] when the rows of the checks themselves may have changed (`ArtifactAuthz` and the
/// members of an artifact group): a user's kept checks are then read again, in work already under way too (ASVS 8.3.2),
/// where Java keeps them until the user's login ends.
static CHECK_WRITES: AtomicU64 = AtomicU64::new(0);

/// The entity facade's entity-changed notice calls this: for a write here, a cluster peer's invalidation, and a
/// whole-cache clear (`None`, every entity). Only the authorization tables, the entity filter tables among them, change
/// the generation.
///
/// The generation moves at once, and again when the write's transaction ends: a session that
/// reloaded in between read the rows from before the commit, or the writer's own rows that a
/// rollback then undid, and must not keep them.
pub(crate) fn note_entity_write(entity_name: Option<&str>) {
    let Some(entity_name) = entity_name else {
        bump_checks();
        bump_memberships();
        return;
    };
    if !is_authz_entity(entity_name) {
        return;
    }
    let bump_generation = match entity_name {
        MEMBERSHIP => bump_memberships,
        "moqui.security.ArtifactAuthz" | "moqui.security.ArtifactGroupMember" => bump_checks,
        _ => bump_generation,
    };
    bump_generation();
    let tx = ExecutionContext::with_current(|ec| ec.factory().entity())
        .flatten()
        .and_then(|facade| facade.transactions_for(entity_name).ok())
        .filter(crate::transaction::TransactionManager::in_transaction);
    if let Some(tx) = tx {
        if let Err(err) = tx.on_commit(bump_generation) {
            tracing::warn!(error = %err, "could not move the authorization generation on commit");
        }
        if let Err(err) = tx.on_rollback(bump_generation) {
            tracing::warn!(error = %err, "could not move the authorization generation on rollback");
        }
    }
}

/// An authorization table (the entity filter tables among them), whose writes move the generation.
pub(crate) fn is_authz_entity(entity_name: &str) -> bool {
    matches!(
        entity_name,
        "moqui.security.ArtifactAuthz"
            | "moqui.security.ArtifactGroupMember"
            | "moqui.security.UserGroupMember"
            | "moqui.security.ArtifactTarpit"
            | "moqui.security.ArtifactTarpitLock"
            | "moqui.security.ArtifactAuthzFilter"
            | "moqui.security.EntityFilterSet"
            | "moqui.security.EntityFilter"
            // the groups' address lists (`login.rs` `GroupLists`)
            | "moqui.security.UserGroup"
    )
}

fn bump_memberships() {
    MEMBERSHIP_WRITES.fetch_add(1, Ordering::SeqCst);
    bump_generation();
}

fn bump_checks() {
    CHECK_WRITES.fetch_add(1, Ordering::SeqCst);
    bump_generation();
}

fn bump_generation() {
    AUTHZ_GENERATION.fetch_add(1, Ordering::SeqCst);
    #[cfg(test)]
    MOVED_HERE.with(|moved| moved.set(moved.get() + 1));
}

#[cfg(test)]
thread_local! {
    /// The moves this thread made. The generation is a process static that other tests move too, so a test of what
    /// moves it counts here.
    static MOVED_HERE: std::cell::Cell<u64> = const { std::cell::Cell::new(0) };
}

#[cfg(test)]
pub(crate) fn moved_here() -> u64 {
    MOVED_HERE.with(std::cell::Cell::get)
}

/// One row of `ArtifactAuthz` joined to a member of its artifact group.
#[derive(Debug)]
pub(crate) struct AuthzCheck {
    pub(crate) artifact_authz_id: String,
    /// The artifact group the record is on: what a user may turn off for agents ([`super::withhold`]).
    pub(crate) artifact_group_id: String,
    pub(crate) authz_type: String,
    pub(crate) authz_action: String,
    pub(crate) authz_service_name: String,
    pub(crate) artifact_name: String,
    pub(crate) artifact_type: String,
    pub(crate) name_is_pattern: bool,
    pub(crate) inherit_authz: bool,
    pub(crate) filter_map: String,
}

/// What was authorized for an artifact frame, and whether a child frame may inherit it.
#[derive(Clone, Debug, Default)]
pub(crate) struct AuthInfo {
    /// Inherited only during the synchronous work of a disabled server JS spec. Never serialized.
    pub(crate) spec_fixture: bool,
    pub(crate) user_id: String,
    pub(crate) authz_type: Option<String>,
    pub(crate) action: Option<String>,
    pub(crate) inheritable: bool,
    pub(crate) granted: Option<bool>,
    pub(crate) aacv: Option<Arc<AuthzCheck>>,
    /// The concrete artifact name and action that matched an inheritable record. An async child rechecks this
    /// artifact, never the record's pattern or a cached allow. Entity frames do not register deferred work.
    pub(crate) grant_source: Option<Arc<(String, String)>>,
    /// In a session narrowed by what the user turned off for agents ([`super::withhold`]): the same frame decided
    /// without the narrowing, asked and not used. The next frame's shadow decision chains from it, the frame is
    /// inheritable only when both are, and its entity filters are those of both records ([`super::filter`]), so the
    /// narrowing never widens through inheritance or row filters. None in a session that is not narrowed.
    pub(crate) unnarrowed: Option<Box<AuthInfo>>,
    /// On a refusal the narrowing made (the shadow decision permits): the artifact group whose record permits without
    /// the narrowing, empty when none is named, for the refusal's text.
    pub(crate) withheld_by: Option<String>,
}

/// What a check reads from the artifact stack: the frame below, whether a frame on the stack carries a deny, and whether
/// authorization is disabled.
#[derive(Debug)]
pub(crate) struct StackAuthz {
    pub(crate) last: Option<AuthInfo>,
    pub(crate) ancestor_deny: bool,
    pub(crate) authz_disabled: bool,
}

impl StackAuthz {
    /// Outside an execution context: nothing below, no deny, and authorization disabled.
    const NO_CONTEXT: Self = Self {
        last: None,
        ancestor_deny: false,
        authz_disabled: true,
    };
}

/// The authorization in place where after-commit work was registered (the tx-commit and tx-rollback rules of a service
/// call): the top frame's [`AuthInfo`], whether a frame on the stack carried a deny, and whether authorization was
/// disabled. The work runs on a context of its own under it (`ExecutionContext::restore_authz`), so it may do what it
/// could have done where it was registered, and no more. The default is the strictest: nothing to inherit, checked.
#[derive(Clone, Debug, Default)]
pub(crate) struct RegisteredAuthz {
    pub(crate) top: Option<AuthInfo>,
    pub(crate) ancestor_deny: bool,
    pub(crate) disabled: bool,
}

impl RegisteredAuthz {
    /// As kept in a queued job's `queuedCall`. The authorization record a frame matched is not kept: a decision reads
    /// only its type, action, user and whether it is inheritable. A narrowed session's frame keeps its decision without
    /// the narrowing too (`unnarrowed`), so rules run later are decided as they would have been where they were
    /// registered.
    pub(crate) fn to_json(&self) -> serde_json::Value {
        let mut root = serde_json::Map::new();
        if let Some(top) = &self.top {
            root.insert("top".into(), frame_json(top));
        }
        root.insert("ancestorDeny".into(), self.ancestor_deny.into());
        root.insert("disabled".into(), self.disabled.into());
        serde_json::Value::Object(root)
    }

    /// The authorization [`Self::to_json`] wrote. Anything missing is the strict default.
    pub(crate) fn from_json(json: Option<&serde_json::Value>) -> Self {
        let Some(json) = json else {
            return Self::default();
        };
        let flag = |value: Option<&serde_json::Value>| value.and_then(serde_json::Value::as_bool).unwrap_or(false);
        Self {
            top: json.get("top").map(|frame| frame_from_json(frame, true)),
            ancestor_deny: flag(json.get("ancestorDeny")),
            disabled: flag(json.get("disabled")),
        }
    }
}

fn frame_json(info: &AuthInfo) -> serde_json::Value {
    let mut frame = serde_json::Map::new();
    frame.insert("userId".into(), info.user_id.clone().into());
    if let Some(authz_type) = &info.authz_type {
        frame.insert("authzType".into(), authz_type.clone().into());
    }
    if let Some(action) = &info.action {
        frame.insert("action".into(), action.clone().into());
    }
    frame.insert("inheritable".into(), info.inheritable.into());
    if let Some(granted) = info.granted {
        frame.insert("granted".into(), granted.into());
    }
    if let Some(unnarrowed) = &info.unnarrowed {
        frame.insert("unnarrowed".into(), frame_json(unnarrowed));
    }
    serde_json::Value::Object(frame)
}

/// A frame [`frame_json`] wrote; its `unnarrowed` frame is read one level down only, as it is kept.
fn frame_from_json(frame: &serde_json::Value, outer: bool) -> AuthInfo {
    let text = |name: &str| frame.get(name).and_then(serde_json::Value::as_str).map(str::to_string);
    AuthInfo {
        spec_fixture: false,
        user_id: text("userId").unwrap_or_default(),
        authz_type: text("authzType"),
        action: text("action"),
        inheritable: frame
            .get("inheritable")
            .and_then(serde_json::Value::as_bool)
            .unwrap_or(false),
        granted: frame.get("granted").and_then(serde_json::Value::as_bool),
        aacv: None,
        grant_source: None,
        unnarrowed: frame
            .get("unnarrowed")
            .filter(|_| outer)
            .map(|shadow| Box::new(frame_from_json(shadow, false))),
        withheld_by: None,
    }
}

impl AuthInfo {
    fn from_check(check: &Arc<AuthzCheck>, user_id: &str, decision: &str, name: &str, action: &str) -> Self {
        // An authorization service can replace the row's type. Children inherit the decision,
        // including a denial recorded while the outer call itself bypassed authorization.
        let granted = decision != AUTHZT_DENY;
        Self {
            spec_fixture: false,
            user_id: user_id.to_string(),
            authz_type: Some(decision.to_string()),
            action: Some(check.authz_action.clone()),
            inheritable: check.inherit_authz,
            granted: Some(granted),
            aacv: Some(Arc::clone(check)),
            grant_source: (granted && check.inherit_authz && check.artifact_type != AT_ENTITY)
                .then(|| Arc::new((name.to_string(), action.to_string()))),
            unnarrowed: None,
            withheld_by: None,
        }
    }

    /// Mark the frame inheritable for any action, as `setAnonymousAuthorizedAll` does.
    pub(crate) fn anonymous_all(&mut self, user_id: &str) {
        if let Some(unnarrowed) = self.unnarrowed.as_mut() {
            unnarrowed.anonymous_all(user_id);
        }
        self.inheritable = true;
        self.user_id = if user_id.is_empty() {
            "_NA_".to_string()
        } else {
            user_id.to_string()
        };
        if self.authz_type.as_deref() != Some(AUTHZT_ALWAYS) {
            self.authz_type = Some(AUTHZT_ALLOW.to_string());
        }
        self.action = Some(AUTHZA_ALL.to_string());
    }

    /// Mark the frame inheritable for view, as `setAnonymousAuthorizedView` does.
    pub(crate) fn anonymous_view(&mut self, user_id: &str) {
        if let Some(unnarrowed) = self.unnarrowed.as_mut() {
            unnarrowed.anonymous_view(user_id);
        }
        self.inheritable = true;
        self.user_id = if user_id.is_empty() {
            "_NA_".to_string()
        } else {
            user_id.to_string()
        };
        if self.authz_type.as_deref() != Some(AUTHZT_ALWAYS) {
            self.authz_type = Some(AUTHZT_ALLOW.to_string());
        }
        if self.action.as_deref() != Some(AUTHZA_ALL) {
            self.action = Some("AUTHZA_VIEW".to_string());
        }
    }
}

/// The enum id for an action name. Ids pass through.
pub(crate) fn action_enum(action: &str) -> &str {
    match action {
        "view" => "AUTHZA_VIEW",
        "create" => "AUTHZA_CREATE",
        "update" => "AUTHZA_UPDATE",
        "delete" => "AUTHZA_DELETE",
        "all" => AUTHZA_ALL,
        other => other,
    }
}

/// True while an [`crate::context::ExecutionContext::enter`] guard is live on this thread.
pub fn context_entered() -> bool {
    ExecutionContext::is_entered()
}

/// Check one artifact without pushing it, against the top of the entered context's stack.
///
/// Allowed when no context is entered or authorization is disabled. This is the check a push makes,
/// for code that only asks.
///
/// # Errors
///
/// Returns an error naming the user, artifact, and action when the user is not authorized.
pub fn authorize(artifact_type: &str, name: &str, action: &str) -> Result<(), Error> {
    authorize_as(artifact_type, name, action, /* is_access */ true)
}

/// [`authorize`], asked and not used: the same decision against the top of the stack (its inheritable grants and
/// denies), but a refusal records no `ArtifactAuthzFailure`. For code that only lists what the user may do, such as the
/// agent's discovery and tool catalog, so that looking does not count as a refused use.
///
/// # Errors
///
/// Returns an error naming the user, artifact, and action when the user is not authorized.
pub fn authorize_unrecorded(artifact_type: &str, name: &str, action: &str) -> Result<(), Error> {
    authorize_as(artifact_type, name, action, /* is_access */ false)
}

fn authorize_as(artifact_type: &str, name: &str, action: &str, is_access: bool) -> Result<(), Error> {
    if !context_entered() {
        return Ok(());
    }
    let StackAuthz {
        last,
        ancestor_deny,
        authz_disabled: disabled,
    } = ExecutionContext::with_current(|ec| ec.stack_authz_state()).unwrap_or(StackAuthz::NO_CONTEXT);
    let permit = Permit {
        requires_authz: true,
        authz_disabled: disabled,
        count_tarpit: false,
        is_access,
        parameters: None,
    };
    let (permitted, info) = is_permitted(artifact_type, name, action, &permit, last.as_ref(), ancestor_deny)?;
    if permitted {
        Ok(())
    } else {
        Err(denied(artifact_type, name, action, &info))
    }
}

/// Whether an `AT_ENTITY` frame for `action` on `name` would be allowed against the top of the stack, and the frame's
/// auth info, as a push decides it (`requires_authz` from the entity's `authorize-skip`), without pushing it, counting a
/// hit or recording a failure: a check of whether the user may, not a use. For a write that needs two actions allowed
/// before it runs, such as an upsert that creates or updates (Parity-Diffs, atomic create-or-update).
///
/// # Errors
///
/// Returns an error when the user's authorization records cannot be read.
pub(super) fn entity_decision(name: &str, action: &str, requires_authz: bool) -> Result<(bool, AuthInfo), Error> {
    if !context_entered() {
        return Ok((true, AuthInfo::default()));
    }
    let StackAuthz {
        last,
        ancestor_deny,
        authz_disabled: disabled,
    } = ExecutionContext::with_current(|ec| ec.stack_authz_state()).unwrap_or(StackAuthz::NO_CONTEXT);
    is_permitted(
        AT_ENTITY,
        name,
        action,
        &Permit {
            requires_authz,
            authz_disabled: disabled,
            count_tarpit: false,
            is_access: false,
            parameters: None,
        },
        last.as_ref(),
        ancestor_deny,
    )
}

/// Authorize `action` on an artifact by its own authorization records only: an inheritable authorization of the frames
/// below (the screen or service asking) is not taken, as it is by [`authorize`]. For the artifacts whose rights are their
/// own whatever asks, git repositories (`AT_GIT_REPOSITORY`): the git server has no frames below, so the code screens
/// and services must not grant more than a clone does. A deny of an ancestor frame still keeps an allow from applying.
///
/// Unlike [`permitted_own`], it answers yes whenever authorization is disabled (a `disableAuthz()` call, a job, a
/// script that turned it off) and outside an execution context: a caller that means "whatever calls the service" must
/// not be reached with authorization off, or must require it first (`ExecutionContext::require_authz`).
pub fn authorize_own(artifact_type: &str, name: &str, action: &str) -> Result<(), Error> {
    authorize_own_as(artifact_type, name, action, /* is_access */ true)
}

/// [`authorize_own`], asked and not used: a refusal records no `ArtifactAuthzFailure`. For a request with no user,
/// which the git server asks about before it answers 401: a git client sends its first request without credentials,
/// so each use of a repository that is not public would write a row (docs/interfaces/Git-Hosting.md, Access).
pub fn authorize_own_unrecorded(artifact_type: &str, name: &str, action: &str) -> Result<(), Error> {
    authorize_own_as(artifact_type, name, action, /* is_access */ false)
}

fn authorize_own_as(artifact_type: &str, name: &str, action: &str, is_access: bool) -> Result<(), Error> {
    if !context_entered() {
        return Ok(());
    }
    let StackAuthz {
        ancestor_deny,
        authz_disabled: disabled,
        ..
    } = ExecutionContext::with_current(|ec| ec.stack_authz_state()).unwrap_or(StackAuthz::NO_CONTEXT);
    let permit = Permit {
        requires_authz: true,
        authz_disabled: disabled,
        count_tarpit: false,
        is_access,
        parameters: None,
    };
    let (permitted, info) = is_permitted(artifact_type, name, action, &permit, None, ancestor_deny)?;
    if permitted {
        Ok(())
    } else {
        Err(denied(artifact_type, name, action, &info))
    }
}

/// Whether the user's own authorization records allow `action` on an artifact, asked and not used: nothing is taken
/// from the stack (no inheritable authorization of a frame below, no deny of one), no hit is counted and no failure
/// recorded. For a screen that shows or refuses a part by whether the user holds another artifact's grant themselves,
/// whatever mount they came through: the System screens' instance administrator sections under another app's root,
/// whose inheritable always-allow would answer [`authorize`] for everyone (plans/archive/Admin-Screens-Down.md).
///
/// It is asked with authorization required, whatever a caller disabled (a `disableAuthz()` call, a job, a script's
/// `disableAuthz()`): a question of the user's own grant has the same answer there, so a deny or no record refuses
/// (Big-Reviews1 2.4). A job runs as its run-as user, whose grant is asked; a call with no user (a job with none,
/// `runAsSystem`) has no grant of its own, so only the records of every user (`ALL_USERS`) can allow it.
///
/// # Errors
///
/// Returns an error when the user's authorization records cannot be read.
pub fn permitted_own(artifact_type: &str, name: &str, action: &str) -> Result<bool, Error> {
    permitted_own_grant(artifact_type, name, action, None)
}

/// Require the actual winning grant when a caller relies on its attached filters (for example, an area administrator).
pub(crate) fn permitted_own_grant(
    artifact_type: &str,
    name: &str,
    action: &str,
    grant: Option<&str>,
) -> Result<bool, Error> {
    if !context_entered() {
        return Ok(grant.is_none());
    }
    // the caller's state comes back when the scope drops, whatever an authorization service run here toggles
    let _required = ExecutionContext::with_current(ExecutionContext::require_authz);
    let (permitted, info) = is_permitted(
        artifact_type,
        name,
        action,
        &Permit {
            requires_authz: true,
            authz_disabled: false,
            count_tarpit: false,
            is_access: false,
            parameters: None,
        },
        None,
        /* ancestor_deny */ false,
    )?;
    Ok(permitted && grant.is_none_or(|id| info.aacv.as_ref().is_some_and(|row| row.artifact_authz_id == id)))
}

/// Whether an authorization service has a say in the screens the current user may open or the services behind a
/// transition: another user in the same groups may then be answered otherwise, which without one they never are.
pub(crate) fn authz_service_decides_screens() -> Result<bool, Error> {
    let _guard = disable_authz_guard()?;
    let checks = user_checks(&entity_facade()?)?;
    Ok(checks.iter().any(|check| {
        !check.authz_service_name.is_empty()
            && matches!(
                check.artifact_type.as_str(),
                "AT_XML_SCREEN" | "AT_XML_SCREEN_TRANS" | "AT_SERVICE"
            )
    }))
}

/// What a push asks of [`is_permitted`].
pub(crate) struct Permit<'a> {
    pub(crate) requires_authz: bool,
    pub(crate) authz_disabled: bool,
    pub(crate) count_tarpit: bool,
    /// A use of the artifact, not a check of whether the user may: only a use records an `ArtifactAuthzFailure`.
    pub(crate) is_access: bool,
    pub(crate) parameters: Option<&'a BTreeMap<String, Value>>,
}

/// The user [`denied`] names when there is none.
const NO_USER: &str = "[No User]";

/// The refusal of a decision [`is_permitted`] returned `info` for, naming the user, artifact and action, and saying so
/// when the narrowing by what the user turned off for agents made it ([`AuthInfo::withheld_by`]).
pub(crate) fn denied(artifact_type: &str, name: &str, action: &str, info: &AuthInfo) -> Error {
    let user = current_user_id().ok().flatten().unwrap_or_default();
    let user = if user.is_empty() { NO_USER.to_string() } else { user };
    let because = match &info.aacv {
        Some(_) if info.granted == Some(false) => DENY_CLAUSE,
        _ => "",
    };
    let off = match info.withheld_by.as_deref() {
        Some("") => format!(": {}", super::withhold::turned_off("an authorization")),
        Some(group) => format!(
            ": {}",
            super::withhold::turned_off(&super::withhold::artifact_group_label(group))
        ),
        None => String::new(),
    };
    Error::of_kind(
        crate::context::ErrorKind::Unauthorized,
        format!("User {user} is not authorized for {artifact_type} [{name}] action {action}{because}{off}"),
    )
    .with_denied(crate::context::DeniedArtifact {
        artifact_type: artifact_type.to_string(),
        name: name.to_string(),
        action: action.to_string(),
    })
}

/// What a refusal [`denied`] made says when a deny record matched.
const DENY_CLAUSE: &str = " because of a deny record";

/// Whether a refusal [`denied`] made came from a deny record that matched the frame, rather than from no record that
/// allows it.
pub(crate) fn denied_by_record(error: &Error) -> bool {
    error.message().contains(DENY_CLAUSE)
}

/// Decide a new frame, as Java `isPermitted` does. Returns the decision and the frame's auth info.
///
/// `last` is the info of the frame below, `ancestor_deny` is true when any frame carries a deny.
pub(crate) fn is_permitted(
    artifact_type: &str,
    name: &str,
    action: &str,
    permit: &Permit<'_>,
    last: Option<&AuthInfo>,
    ancestor_deny: bool,
) -> Result<(bool, AuthInfo), Error> {
    let Some(withheld) = super::withhold::withheld().filter(|held| !held.artifact_groups.is_empty()) else {
        let pass = Pass {
            checks: Checks::Narrowed(None),
            answers: None,
        };
        return decide(artifact_type, name, action, permit, last, ancestor_deny, &pass);
    };
    // Narrowed: the decision as the narrowing has it, and its shadow without the narrowing, asked and not used (no
    // tarpit hit, no failure row), chained from the frame below's own shadow. Both must permit, so a withheld record
    // never lets an inherited grant or a record with fewer filters take its place.
    // an authorization service answers once for both decisions
    let answers = std::cell::RefCell::new(HashMap::new());
    let narrowing = Pass {
        checks: Checks::Narrowed(Some(&withheld.artifact_groups)),
        answers: Some(&answers),
    };
    let (permitted, mut info) = decide(artifact_type, name, action, permit, last, ancestor_deny, &narrowing)?;
    let asked = Permit {
        requires_authz: permit.requires_authz,
        authz_disabled: permit.authz_disabled,
        count_tarpit: false,
        is_access: false,
        parameters: permit.parameters,
    };
    let shadow_last = last.map(|last| last.unnarrowed.as_deref().unwrap_or(last));
    let (shadow_permitted, mut shadow) = decide(
        artifact_type,
        name,
        action,
        &asked,
        shadow_last,
        ancestor_deny,
        &Pass {
            checks: Checks::Unnarrowed,
            answers: Some(&answers),
        },
    )?;
    // a refusal of the shadow alone is a use refused as an un-narrowed run's would be: its failure row is written
    if permitted && !shadow_permitted && permit.is_access && permit.requires_authz && !permit.authz_disabled {
        let _guard = disable_authz_guard()?;
        let facade = entity_facade()?;
        let user_id = current_user_id()?.unwrap_or_default();
        let is_deny = shadow.authz_type.as_deref() == Some(AUTHZT_DENY);
        record_failure(&facade, artifact_type, name, action_enum(action), &user_id, is_deny);
    }
    shadow.unnarrowed = None;
    shadow.withheld_by = None;
    info.inheritable &= shadow.inheritable;
    info.withheld_by = (!permitted && shadow_permitted).then(|| {
        shadow
            .aacv
            .as_ref()
            .map(|check| check.artifact_group_id.clone())
            .filter(|group| withheld.artifact_groups.contains(group))
            .unwrap_or_default()
    });
    info.unnarrowed = Some(Box::new(shadow));
    Ok((permitted && shadow_permitted, info))
}

/// What one [`decide`] reads: which of the user's checks, and, in a narrowed session, the answers of the authorization
/// services the decision and its shadow share (by `artifactAuthzId`), so each service runs once per frame.
struct Pass<'a> {
    checks: Checks<'a>,
    answers: Option<&'a std::cell::RefCell<HashMap<String, Option<String>>>>,
}

/// Which of the user's checks a decision reads.
#[derive(Clone, Copy, PartialEq, Eq)]
enum Checks<'a> {
    /// As every decision does: narrowed by the withheld artifact groups when the session has them.
    Narrowed(Option<&'a std::collections::BTreeSet<String>>),
    /// Without the narrowing: the shadow decision of a narrowed session ([`is_permitted`]).
    Unnarrowed,
}

fn decide(
    artifact_type: &str,
    name: &str,
    action: &str,
    permit: &Permit<'_>,
    last: Option<&AuthInfo>,
    ancestor_deny: bool,
    pass: &Pass<'_>,
) -> Result<(bool, AuthInfo), Error> {
    let is_entity = artifact_type == AT_ENTITY;
    // A login or logout below a parent must not carry the previous user's authority into a new
    // session. Only a frame explicitly marked anonymous for any identity spans that change.
    let last = last.filter(|parent| {
        parent.user_id == "_NA_" || with_session(|session| session.user_id().unwrap_or_default() == parent.user_id)
    });
    let inherited = |info: &mut AuthInfo| {
        if let Some(last) = last {
            *info = last.clone();
        }
    };
    let mut info = AuthInfo::default();
    // Entities are checked while the checks themselves read entities, so this must not recurse.
    if (!permit.requires_authz || permit.authz_disabled) && is_entity {
        if last.is_some_and(|last| last.inheritable) {
            inherited(&mut info);
        }
        return Ok((true, info));
    }
    if !context_entered() {
        return Ok((true, info));
    }
    // As Java, a frame that is not an entity is still counted for the tarpit and matched against the user's checks
    // while authorization is disabled: nothing below refuses it then, but it records what was authorized.
    let action_id = action_enum(action);
    if !is_entity
        && permit.count_tarpit
        && artifact_flag(artifact_type, "tarpit-enabled")
        && (permit.requires_authz || (artifact_type != "AT_XML_SCREEN" && artifact_type != "AT_REST_PATH"))
    {
        // Nothing is refused while authorization is disabled, so checks that cannot be read (a run with no
        // database) are passed over.
        match check_tarpit(artifact_type, name) {
            Err(err) if permit.authz_disabled && err.kind() != crate::context::ErrorKind::Tarpit => {
                tracing::debug!(error = %err, "tarpit checks not read while authorization is disabled");
            }
            outcome => outcome?,
        }
    }
    if let Some(last) = last {
        if last.inheritable
            && last.authz_type.as_deref() == Some(AUTHZT_ALWAYS)
            && (last.action.as_deref() == Some(AUTHZA_ALL) || last.action.as_deref() == Some(action_id))
        {
            return Ok((true, last.clone()));
        }
    }
    if !artifact_flag(artifact_type, "authz-enabled") {
        inherited(&mut info);
        return Ok((true, info));
    }
    let user_id = current_user_id()?.unwrap_or_default();
    let mut deny: Option<Arc<AuthzCheck>> = None;
    let mut allow: Option<Arc<AuthzCheck>> = None;
    {
        let _guard = disable_authz_guard()?;
        let facade = entity_facade()?;
        let (checks, withheld) = match pass.checks {
            Checks::Narrowed(withheld) => (user_checks(&facade), withheld),
            Checks::Unnarrowed => (unnarrowed_checks(&facade), None),
        };
        let checks = match checks {
            Err(err) if permit.authz_disabled => {
                tracing::debug!(error = %err, "authz checks not read while authorization is disabled");
                Arc::default()
            }
            checks => checks?,
        };
        for check in checks.iter() {
            if check.artifact_type != artifact_type
                || !(check.authz_action == AUTHZA_ALL || check.authz_action == action_id)
                || !(check.name_is_pattern || check.artifact_name == name)
            {
                continue;
            }
            match record_applies(check, name, permit.parameters) {
                Ok(true) => {}
                Ok(false) => continue,
                Err(err) => {
                    // A record that cannot be evaluated fails closed: a deny applies, anything else does not.
                    tracing::error!(
                        artifact_authz_id = %check.artifact_authz_id,
                        authz_type = %check.authz_type,
                        error = %err,
                        "authz record did not evaluate; a deny applies and an allow does not"
                    );
                    if check.authz_type == AUTHZT_DENY {
                        deny = Some(Arc::clone(check));
                    }
                    continue;
                }
            }
            let mut authz_type = check.authz_type.clone();
            if !check.authz_service_name.is_empty() {
                let known = pass
                    .answers
                    .and_then(|answers| answers.borrow().get(&check.artifact_authz_id).cloned());
                let answer = match known {
                    Some(answer) => answer,
                    None => {
                        let answer =
                            authz_service_type(&check.authz_service_name, &user_id, action_id, artifact_type, name)?;
                        if let Some(answers) = pass.answers {
                            answers
                                .borrow_mut()
                                .insert(check.artifact_authz_id.clone(), answer.clone());
                        }
                        answer
                    }
                };
                if let Some(overridden) = answer {
                    authz_type = overridden;
                }
            }
            // a withheld group's record counts only as a deny: one whose authorization service may answer either way
            // is kept in the narrowed checks for that (user_checks)
            if authz_type != AUTHZT_DENY && withheld.is_some_and(|groups| groups.contains(&check.artifact_group_id)) {
                continue;
            }
            match authz_type.as_str() {
                AUTHZT_DENY => deny = Some(Arc::clone(check)),
                AUTHZT_ALWAYS => return Ok((true, AuthInfo::from_check(check, &user_id, AUTHZT_ALWAYS, name, action))),
                AUTHZT_ALLOW if deny.is_none() && !ancestor_deny => allow = Some(Arc::clone(check)),
                _ => {}
            }
        }
        if let Some(check) = deny {
            info = AuthInfo::from_check(&check, &user_id, AUTHZT_DENY, name, action);
            if !permit.requires_authz || permit.authz_disabled {
                return Ok((true, info));
            }
            if permit.is_access {
                record_failure(&facade, artifact_type, name, action_id, &user_id, true);
            }
            return Ok((false, info));
        }
        if let Some(check) = allow {
            return Ok((true, AuthInfo::from_check(&check, &user_id, AUTHZT_ALLOW, name, action)));
        }
        if let Some(last) = last {
            if last.inheritable
                && (last.action.as_deref() == Some(AUTHZA_ALL) || last.action.as_deref() == Some(action_id))
                && last.authz_type.as_deref() != Some(AUTHZT_DENY)
            {
                return Ok((true, last.clone()));
            }
        }
        if !permit.requires_authz || permit.authz_disabled {
            if last.is_some_and(|last| last.inheritable) {
                inherited(&mut info);
            }
            return Ok((true, info));
        }
        if permit.is_access {
            record_failure(&facade, artifact_type, name, action_id, &user_id, false);
        }
    }
    info.granted = Some(false);
    Ok((false, info))
}

fn disable_authz_guard() -> Result<crate::context::AuthzGuard, Error> {
    ExecutionContext::with_current(|ec| ec.disable_authz())
        .ok_or_else(|| Error::new("User is not authorized (no execution context)"))
}

/// Whether the record's name pattern and `filterMap` match. An error means the record could not
/// be evaluated: an invalid pattern, or a `filterMap` that does not evaluate.
fn record_applies(
    check: &AuthzCheck,
    name: &str,
    parameters: Option<&BTreeMap<String, Value>>,
) -> Result<bool, String> {
    if check.name_is_pattern && !pattern_matches(&check.artifact_name, name)? {
        return Ok(false);
    }
    if !check.filter_map.is_empty() && !filter_map_matches(&check.filter_map, parameters)? {
        return Ok(false);
    }
    Ok(true)
}

pub(super) fn pattern_matches(pattern: &str, name: &str) -> Result<bool, String> {
    moqui_lib::object::compare(&Value::string(name), "matches", &Value::string(pattern), "String")
        .map_err(|err| format!("name pattern [{pattern}]: {err}"))
}

/// Every entry of the check's `filterMap` must equal the same parameter. A probe without
/// parameters cannot establish that a resource belongs to this user. An empty map is unconditional.
fn filter_map_matches(expression: &str, parameters: Option<&BTreeMap<String, Value>>) -> Result<bool, String> {
    // A skipped script returns an empty map, which would turn a conditional grant into an unconditional one.
    if crate::script::preview::skipped() {
        return Err("filterMap cannot be evaluated in a nested preview".to_string());
    }
    let wanted = crate::script::eval_map(expression).map_err(|err| format!("filterMap [{expression}]: {err}"))?;
    Ok(wanted
        .iter()
        .all(|(key, value)| parameters.and_then(|map| map.get(key)) == Some(value)))
}

/// The service named on an authz record may change the record's type. A call that leaves errors fails the check, where
/// Java goes on with the record's type: a failing authz service must not authorize (accepted, P6b-16, the AGENTS.md
/// rule to stay strict where it protects security).
fn authz_service_type(
    service: &str,
    user_id: &str,
    action_id: &str,
    artifact_type: &str,
    name: &str,
) -> Result<Option<String>, Error> {
    let mut parameters = BTreeMap::new();
    parameters.insert("userId".to_string(), Value::string(user_id));
    parameters.insert("authzActionEnumId".to_string(), Value::string(action_id));
    parameters.insert("artifactTypeEnumId".to_string(), Value::string(artifact_type));
    parameters.insert("artifactName".to_string(), Value::string(name));
    // An authorization service is part of deciding a grant. Do not ask it to authorize itself
    // when a nested call restores authorization inside the decision's disabled scope.
    let options = crate::service::call::CallOptions {
        disable_authz: true,
        ..Default::default()
    };
    let result = crate::service::call::sync_checked(service, &parameters, &options)?;
    Ok(result
        .get("authzTypeEnumId")
        .map(moqui_lib::object::to_plain_string)
        .filter(|text| !text.is_empty()))
}

/// The failure row of a write the user's entity filters refuse ([`super::filter::outside_write`]).
pub(super) fn record_entity_failure(name: &str, action: &str, user_id: &str) {
    let guard = disable_authz_guard();
    if let (Ok(_guard), Ok(facade)) = (guard, entity_facade()) {
        record_failure(&facade, AT_ENTITY, name, action_enum(action), user_id, false);
    }
}

/// Write the failure row. It is advisory, so a failure here is logged and the decision stands.
fn record_failure(
    facade: &EntityFacade,
    artifact_type: &str,
    name: &str,
    action_id: &str,
    user_id: &str,
    is_deny: bool,
) {
    let outcome = (|| -> Result<(), Error> {
        let mut row = facade.make_value("moqui.security.ArtifactAuthzFailure")?;
        row.set_sequenced_id_primary(facade)?;
        row.set("artifactName", Value::string(name));
        row.set("artifactTypeEnumId", Value::string(artifact_type));
        row.set("authzActionEnumId", Value::string(action_id));
        row.set("userId", Value::string(user_id));
        row.set("failureDate", super::login::now_value());
        row.set("isDeny", Value::string(if is_deny { "Y" } else { "N" }));
        let client_ip = super::login::client_ip();
        if !client_ip.is_empty() {
            row.set("clientIpAddress", Value::String(client_ip));
        }
        row.create(facade)?;
        Ok(())
    })();
    if let Err(err) = outcome {
        tracing::warn!(error = %err, "could not record an artifact authorization failure");
    }
}

/// The tarpit's user id for a caller with nobody signed in: `_ANON_` and a digest of the client address (an IPv6
/// address by its /64, which one client holds), short enough for `ArtifactTarpitLock.userId`; empty with no address
/// (work outside a request), as before.
pub(crate) fn anonymous_tarpit_subject(client_ip: &str) -> String {
    let Ok(address) = client_ip.trim().parse::<std::net::IpAddr>() else {
        return String::new();
    };
    let client = match address.to_canonical() {
        std::net::IpAddr::V6(v6) => {
            let mut segments = v6.segments();
            segments[4..].fill(0);
            std::net::Ipv6Addr::from(segments).to_string()
        }
        v4 => v4.to_string(),
    };
    match super::password::hash_login_key(&client) {
        Ok(digest) => format!("_ANON_{}", &digest[..16.min(digest.len())]),
        Err(_) => String::new(),
    }
}

/// Velocity limit. Counts hits per user and artifact and locks the artifact when a rule is exceeded.
fn check_tarpit(artifact_type: &str, name: &str) -> Result<(), Error> {
    let _guard = disable_authz_guard()?;
    let facade = entity_facade()?;
    let checks = tarpit_checks(&facade, artifact_type)?;
    // the rules for this artifact first: with none, no user, key or lock of the hit map is needed
    // (plans/archive/Profiling3.md W7), as for an artifact type that has rules but not for this name
    let matching: Vec<_> = checks
        .iter()
        .filter(|check| {
            if check.name_is_pattern {
                pattern_matches(&check.artifact_name, name).unwrap_or_else(|err| {
                    tracing::error!(error = %err, "tarpit record did not evaluate; it does not apply");
                    false
                })
            } else {
                check.artifact_name == name
            }
        })
        .collect();
    if matching.is_empty() {
        return Ok(());
    }
    // with nobody signed in, the hits and the lock are the client address's, so one client past the limit does not lock
    // the artifact for every signed-out visitor (SEC-WEB-14): the request's, else the one `with_client_ip` gave (a
    // host route with no web request, such as the MCP server's OAuth registration)
    let user_id = match current_user_id()?.filter(|id| !id.is_empty()) {
        Some(user_id) => user_id,
        None => anonymous_tarpit_subject(&super::login::client_ip()),
    };
    let key = format!("{user_id}@{artifact_type}:{name}");
    let now = now_millis();
    let times = ExecutionContext::with_current(|ec| ec.factory().tarpit_times(&key)).unwrap_or_default();
    let mut lock_for = 0_i64;
    let mut longest = 0_i64;
    // a page the server told to look for changes: held to a lock there is, and no hit of the user's
    let counted = !crate::watch::check::uncounted();
    for check in matching.iter().filter(|_| counted) {
        let window_ms = check.max_hits_duration.saturating_mul(1000);
        longest = longest.max(window_ms);
        let recent = times
            .iter()
            .filter(|time| now - **time >= 0 && now - **time < window_ms)
            .count();
        // The current hit counts too.
        let hits = i64::try_from(recent).unwrap_or(i64::MAX).saturating_add(1);
        if hits > check.max_hits_count && check.tarpit_duration > lock_for {
            lock_for = check.tarpit_duration;
            tracing::warn!(
                user = %user_id,
                artifact = %key,
                "tarpit limit exceeded; locking for {lock_for} seconds"
            );
        }
    }
    if counted {
        ExecutionContext::with_current(|ec| {
            ec.factory().record_tarpit_hit(&key, now, longest.max(60_000));
        });
    }
    let releases = tarpit_releases(&facade, &user_id, name, artifact_type)?;
    let now_value = super::login::now_value();
    for release in releases.iter() {
        if moqui_lib::object::compare_obj(release, &now_value).ok() == Some(std::cmp::Ordering::Greater) {
            let seconds = match release {
                Value::Timestamp(stamp) => (stamp.as_millisecond() - now) / 1000,
                _ => 0,
            };
            return Err(Error::of_kind(
                crate::context::ErrorKind::Tarpit,
                format!(
                    "User {user_id} has accessed {artifact_type} {name} too many times; retry after {seconds} seconds"
                ),
            )
            .with_retry_after(u64::try_from(seconds).unwrap_or(0)));
        }
    }
    if lock_for > 0 {
        let release = moqui_lib::object::basic_convert(
            &Value::I64(now.saturating_add(lock_for.saturating_mul(1000))),
            "Timestamp",
        )
        .value;
        let mut row = facade.make_value("moqui.security.ArtifactTarpitLock")?;
        row.set_sequenced_id_primary(&facade)?;
        row.set("userId", Value::string(&user_id));
        row.set("artifactName", Value::string(name));
        row.set("artifactTypeEnumId", Value::string(artifact_type));
        row.set("releaseDateTime", release);
        row.create(&facade)?;
        ExecutionContext::with_current(|ec| ec.factory().clear_tarpit_hits(&key));
    }
    Ok(())
}

/// The release times of the user's tarpit locks of one artifact, kept in memory per facade until the authorization
/// generation moves: a lock write moves it ([`is_authz_entity`]), here or on a cluster peer. A request that the tarpit
/// counts read the locks every time before (plans/archive/TX-Cache.md, found along the way).
#[derive(Default)]
struct TarpitLocks {
    generation: u64,
    releases: HashMap<(String, String, String), Arc<[Value]>>,
}

fn tarpit_releases(
    facade: &EntityFacade,
    user_id: &str,
    name: &str,
    artifact_type: &str,
) -> Result<Arc<[Value]>, Error> {
    let key = (user_id.to_string(), artifact_type.to_string(), name.to_string());
    let loaded_at = generation();
    let known = facade.with_slot_read(TarpitLocks::default, |locks| {
        (locks.generation == loaded_at)
            .then(|| locks.releases.get(&key).cloned())
            .flatten()
    });
    if let Some(known) = known {
        return Ok(known);
    }
    let rows = facade
        .find("moqui.security.ArtifactTarpitLock")?
        .eq("userId", Value::string(user_id))
        .eq("artifactName", Value::string(name))
        .eq("artifactTypeEnumId", Value::string(artifact_type))
        .list()?;
    let releases: Arc<[Value]> = rows
        .values()
        .iter()
        .filter_map(|row| row.get("releaseDateTime").filter(|value| !value.is_null()).cloned())
        .collect();
    facade.with_slot(TarpitLocks::default, |locks| {
        if locks.generation != loaded_at {
            locks.generation = loaded_at;
            locks.releases.clear();
        }
        // A lock written while this read ran moved the generation: the next read loads again.
        if generation() == loaded_at {
            locks.releases.insert(key, Arc::clone(&releases));
        }
    });
    Ok(releases)
}

fn artifact_flag(artifact_type: &str, flag: &str) -> bool {
    ExecutionContext::with_current(|ec| ec.factory().artifact_flag(artifact_type, flag)).unwrap_or(false)
}

/// True when `artifact-execution` for this type has `authz-enabled="true"`.
pub(crate) fn authz_enabled_for(artifact_type: &str) -> bool {
    artifact_flag(artifact_type, "authz-enabled")
}

pub(super) fn generation() -> u64 {
    AUTHZ_GENERATION.load(Ordering::SeqCst)
}

/// Refresh generation-bound caches. The user's checks are read again only after a write to their own rows
/// ([`CHECK_WRITES`]), after one to the memberships that changes the user's groups ([`note_written_memberships`]), or once a
/// membership started or ended by its own dates ([`AuthzCache::pass_boundary`]); any other write leaves them.
fn with_cache<T>(body: impl FnOnce(&mut AuthzCache) -> T) -> T {
    // the checks' count first: a write that moves both between the two reads leaves the generation to move once more
    let check_writes = CHECK_WRITES.load(Ordering::SeqCst);
    let now = generation();
    with_session(|session| {
        let cache = &mut session.authz;
        cache.pass_boundary();
        if cache.generation != now {
            cache.generation = now;
            cache.groups = None;
            cache.tarpit.clear();
        }
        if cache.check_writes != check_writes {
            cache.check_writes = check_writes;
            cache.checks = None;
            cache.unnarrowed = None;
        }
        body(cache)
    })
}

/// Which writes to the authorization tables drop a kept read. One a write overlapped is returned but not kept.
#[derive(Clone, Copy, PartialEq)]
enum Across {
    /// Any of them.
    Write,
    /// One to the rows of the checks themselves ([`CHECK_WRITES`]).
    CheckWrite,
}

/// How often a read is made again when a membership started or ended while it ran. Each one is a boundary of the user's
/// own rows, so a second is rare.
const BOUNDARY_READS: usize = 3;

/// What `read` finds in the session's cache, or else what `load` returns, kept by `store` unless something moved since
/// the load began: what `across` names, and a membership that started or ended. Such a load
/// read the memberships of before, and its boundary is already passed, so kept it would never be dropped. It is made
/// again, and not kept if that goes on.
fn cached<T: Clone>(
    across: Across,
    read: impl Fn(&AuthzCache) -> Option<T>,
    load: impl Fn() -> Result<T, Error>,
    store: impl Fn(&mut AuthzCache, T),
) -> Result<T, Error> {
    let mut tries = 1;
    loop {
        let moved = |cache: &AuthzCache| match across {
            Across::Write => cache.generation,
            Across::CheckWrite => cache.check_writes,
        };
        let (written, passed, found) = with_cache(|cache| (moved(cache), cache.boundaries_passed, read(cache)));
        if let Some(found) = found {
            return Ok(found);
        }
        let value = load()?;
        let current = with_cache(|cache| {
            let current = cache.boundaries_passed == passed;
            if current && moved(cache) == written {
                store(cache, value.clone());
            }
            current
        });
        if current || tries == BOUNDARY_READS {
            return Ok(value);
        }
        tries += 1;
    }
}

/// Read the memberships again when one was written since they were last read and the user's checks are kept: when the
/// user's groups are not those the checks were read for any more, the checks go, so a membership ended or given takes
/// effect in work already under way (ASVS 8.3.2); a start or end the write set for later takes effect then. The groups
/// are compared whoever read them: a service's, screen's or REST call's own look at them (its tarpit) comes before its
/// check, and leaves nothing to read here. A write of another user's membership costs one read and leaves the checks. A
/// failed read is logged and made again at the next check, which would have made none before the write.
fn note_written_memberships(facade: &EntityFacade) {
    let stale = with_cache(|cache| {
        let kept = cache.checks.is_some() || cache.unnarrowed.is_some();
        let writes = MEMBERSHIP_WRITES.load(Ordering::SeqCst);
        kept && cache.memberships_read.is_some_and(|read_at| read_at != writes)
    });
    if stale {
        if let Err(err) = load_user_groups(facade) {
            tracing::warn!(error = %err, "could not read the user's group memberships again");
        }
    }
    with_session(|session| {
        let cache = &mut session.authz;
        let (Some(checked), Some(read)) = (&cache.checked_groups, &cache.groups_read) else {
            return;
        };
        if Arc::ptr_eq(checked, read) {
            return;
        }
        if checked != read {
            cache.checks = None;
            cache.unnarrowed = None;
        }
        // compared once for each read
        cache.checked_groups = Some(Arc::clone(read));
    });
}

/// The current user's groups, `ALL_USERS` included, as `ec.user.userGroupIdSet`.
///
/// # Errors
///
/// Returns an error when the memberships cannot be read.
pub fn current_user_groups() -> Result<Arc<HashSet<String>>, Error> {
    let Some(facade) = ExecutionContext::with_current(|ec| ec.factory().entity()).flatten() else {
        return Ok(Arc::new(HashSet::from(["ALL_USERS".to_string()])));
    };
    let _authz = ExecutionContext::with_current(ExecutionContext::disable_authz);
    user_groups(&facade)
}

/// The user's groups: `ALL_USERS` and each group with an open membership.
fn user_groups(facade: &EntityFacade) -> Result<Arc<HashSet<String>>, Error> {
    cached(
        Across::Write,
        |cache| cache.groups.clone(),
        || load_user_groups(facade),
        |cache, groups| cache.groups = Some(groups),
    )
}

fn load_user_groups(facade: &EntityFacade) -> Result<Arc<HashSet<String>>, Error> {
    let mut groups = HashSet::new();
    groups.insert("ALL_USERS".to_string());
    let mut dates: Vec<Value> = Vec::new();
    let writes = MEMBERSHIP_WRITES.load(Ordering::SeqCst);
    if let Some(user_id) = current_user_id()?.filter(|id| !id.is_empty()) {
        let now = super::login::now_value();
        let rows = facade.find(MEMBERSHIP)?.eq("userId", Value::string(&user_id)).list()?;
        for row in rows.values() {
            let starts_and_ends = [row.get("fromDate"), row.get("thruDate")];
            dates.extend(
                starts_and_ends
                    .into_iter()
                    .flatten()
                    .filter(|date| !date.is_null() && grant_not_ended(Some(date), &now))
                    .cloned(),
            );
            if !membership_open(row, &now) {
                continue;
            }
            let group = text(row, "userGroupId");
            if !group.is_empty() {
                groups.insert(group);
            }
        }
    }
    // Noted even when the groups are not kept (a write overlapped the read), since checks read for them may be. An
    // earlier one noted before stays: checks kept across a write were read under it.
    let groups = Arc::new(groups);
    with_session(|session| {
        session.authz.note_boundaries(dates);
        session.authz.memberships_read = Some(writes);
        session.authz.groups_read = Some(Arc::clone(&groups));
    });
    Ok(groups)
}

/// The user's checks as every decision reads them: narrowed by what the user turned off for agents, when a run set it
/// ([`super::withhold::set_withheld`]). The narrowing drops the allow and always-allow records of a withheld artifact
/// group and keeps every deny, so it never widens what the user may do. A withheld group's record with an
/// authorization service is kept, since the service may answer deny; [`decide`] counts it only as a deny.
fn user_checks(facade: &EntityFacade) -> Result<Arc<[Arc<AuthzCheck>]>, Error> {
    note_written_memberships(facade);
    cached(
        Across::CheckWrite,
        |cache| cache.checks.clone(),
        || {
            // The user's full checks are kept beside the narrowed ones: lifting the narrowing for a while
            // (scoped_withheld, discovery's "off" checks) does not read them again.
            let all = unnarrowed_checks(facade)?;
            let withheld =
                with_session(|session| session.authz.withheld.clone()).filter(|held| !held.artifact_groups.is_empty());
            let mut protected = std::collections::BTreeSet::new();
            if super::withhold::floor_scope().is_some() {
                for group in user_groups(facade)?.iter() {
                    protected.extend(crate::service::protected_grants(facade, group)?);
                }
            }
            if withheld.is_none() && protected.is_empty() {
                return Ok(all);
            }
            Ok(all
                .iter()
                .filter(|check| {
                    check.authz_type == AUTHZT_DENY
                        || (!protected.contains(&check.artifact_authz_id)
                            && (!check.authz_service_name.is_empty()
                                || withheld.as_ref().is_none_or(|held| {
                                    !held.artifact_groups.contains(&check.artifact_group_id)
                                })))
                })
                .cloned()
                .collect())
        },
        |cache, checks| cache.checks = Some(checks),
    )
}

/// The user's checks without the narrowing: what a refusal is compared with to name what the user turned off.
fn unnarrowed_checks(facade: &EntityFacade) -> Result<Arc<[Arc<AuthzCheck>]>, Error> {
    note_written_memberships(facade);
    cached(
        Across::CheckWrite,
        |cache| cache.unnarrowed.clone(),
        || load_user_checks(facade),
        |cache, checks| cache.unnarrowed = Some(checks),
    )
}

/// One `ArtifactAuthzCheckView` read per group, as Java's `getArtifactAuthzCheckList`. The groups are noted with the
/// checks ([`note_written_memberships`]).
fn load_user_checks(facade: &EntityFacade) -> Result<Arc<[Arc<AuthzCheck>]>, Error> {
    let groups = user_groups(facade)?;
    with_session(|session| session.authz.checked_groups = Some(Arc::clone(&groups)));
    let ordered: Vec<&String> = groups.iter().collect();
    load_group_checks(facade, ordered)
}

/// Whether the authorization rows of `groups` permit `action` on an artifact, read the way a user's checks are
/// ([`load_user_checks`]) but for the groups alone, with the precedence a user's own check has ([`is_permitted`]): an
/// always-allow permits, overriding a deny; else a deny refuses; else an allow permits; else nothing does. An agent's
/// role group bounds what its tools may do this way (plans/archive/LLM-A2A-Assist.md 4.3); the tool then runs as the user, so
/// the user's own checks apply as well. A record with an authorization service counts as its own type, since the
/// service decides for a user and there is none here. A record with a `filterMap` is not supported for a role group,
/// which has no request parameters to match: it refuses as a deny does, whatever its type (logged), so such a row
/// never widens what an agent may do.
///
/// # Errors
///
/// Returns an error when the rows cannot be read.
pub fn group_permits(groups: &[String], artifact_type: &str, name: &str, action: &str) -> Result<bool, Error> {
    let _guard = disable_authz_guard()?;
    let facade = entity_facade()?;
    let checks = load_group_checks(&facade, groups.iter().collect())?;
    let action_id = action_enum(action);
    let mut deny = false;
    let mut allow = false;
    for check in checks.iter() {
        if check.artifact_type != artifact_type
            || !(check.authz_action == AUTHZA_ALL || check.authz_action == action_id)
            || !(check.name_is_pattern || check.artifact_name == name)
        {
            continue;
        }
        if check.name_is_pattern {
            match pattern_matches(&check.artifact_name, name) {
                Ok(true) => {}
                Ok(false) => continue,
                Err(err) => {
                    // as for a user: a record that does not evaluate denies when it is a deny, and allows nothing
                    tracing::error!(artifact_authz_id = %check.artifact_authz_id, error = %err, "authz record did not evaluate");
                    deny |= check.authz_type == AUTHZT_DENY;
                    continue;
                }
            }
        }
        if !check.filter_map.is_empty() {
            tracing::warn!(
                artifact_authz_id = %check.artifact_authz_id,
                "an authz record with a filterMap is not supported for an agent role group, so it refuses"
            );
            deny = true;
            continue;
        }
        match check.authz_type.as_str() {
            AUTHZT_ALWAYS => return Ok(true),
            AUTHZT_DENY => deny = true,
            AUTHZT_ALLOW => allow = true,
            _ => {}
        }
    }
    Ok(!deny && allow)
}

/// The `ArtifactAuthzCheckView` rows of `groups`, one read per group in name order.
fn load_group_checks(facade: &EntityFacade, mut ordered: Vec<&String>) -> Result<Arc<[Arc<AuthzCheck>]>, Error> {
    ordered.sort();
    ordered.dedup();
    let mut checks = Vec::new();
    for group in ordered {
        // Read through the entity cache, as Java's `useCache(true)`: a member write evicts it.
        let rows = facade
            .find("moqui.security.ArtifactAuthzCheckView")?
            .eq("userGroupId", Value::string(group))
            .use_cache(true)
            .list()?;
        for row in rows.values() {
            let authz_id = text(row, "artifactAuthzId");
            let artifact_name = text(row, "artifactName");
            let artifact_type = text(row, "artifactTypeEnumId");
            if authz_id.is_empty() || artifact_name.is_empty() || artifact_type.is_empty() {
                continue;
            }
            checks.push(Arc::new(AuthzCheck {
                artifact_authz_id: authz_id,
                artifact_group_id: text(row, "artifactGroupId"),
                authz_type: text(row, "authzTypeEnumId"),
                authz_action: text(row, "authzActionEnumId"),
                authz_service_name: text(row, "authzServiceName"),
                artifact_name,
                artifact_type,
                name_is_pattern: text(row, "nameIsPattern") == "Y",
                inherit_authz: text(row, "inheritAuthz") == "Y",
                filter_map: text(row, "filterMap"),
            }));
        }
    }
    Ok(checks.into())
}

fn tarpit_checks(facade: &EntityFacade, artifact_type: &str) -> Result<Arc<[TarpitCheck]>, Error> {
    cached(
        Across::Write,
        |cache| cache.tarpit.get(artifact_type).cloned(),
        || load_tarpit_checks(facade, artifact_type),
        |cache, checks| {
            cache.tarpit.insert(artifact_type.to_string(), checks);
        },
    )
}

/// One `ArtifactTarpitCheckView` read per group for the type, as Java's `getArtifactTarpitCheckList`.
fn load_tarpit_checks(facade: &EntityFacade, artifact_type: &str) -> Result<Arc<[TarpitCheck]>, Error> {
    let groups = user_groups(facade)?;
    let mut ordered: Vec<&String> = groups.iter().collect();
    ordered.sort();
    let mut checks = Vec::new();
    for group in ordered {
        let rows = facade
            .find("moqui.security.ArtifactTarpitCheckView")?
            .eq("userGroupId", Value::string(group))
            .eq("artifactTypeEnumId", Value::string(artifact_type))
            .use_cache(true)
            .list()?;
        for row in rows.values() {
            checks.push(TarpitCheck {
                artifact_name: text(row, "artifactName"),
                name_is_pattern: text(row, "nameIsPattern") == "Y",
                max_hits_count: number(row, "maxHitsCount"),
                max_hits_duration: number(row, "maxHitsDuration"),
                tarpit_duration: number(row, "tarpitDuration"),
            });
        }
    }
    Ok(checks.into())
}

/// Whether a group membership or permission is in effect at this instant.
pub fn membership_open(row: &EntityValue, now: &Value) -> bool {
    grant_open(row.get("fromDate"), row.get("thruDate"), now)
}

/// Session reads and grant checks use the same half-open interval. A missing start never grants access.
pub(crate) fn grant_open(from: Option<&Value>, thru: Option<&Value>, now: &Value) -> bool {
    from.is_some_and(|start| {
        !start.is_null() && moqui_lib::object::compare_obj(start, now).is_ok_and(std::cmp::Ordering::is_le)
    }) && grant_not_ended(thru, now)
}

/// A scheduled sealed permission is already relevant when giving someone a membership in its group.
pub(crate) fn grant_not_ended(thru: Option<&Value>, now: &Value) -> bool {
    match thru {
        None | Some(Value::Null) => true,
        Some(end) => moqui_lib::object::compare_obj(end, now).is_ok_and(std::cmp::Ordering::is_gt),
    }
}

fn number(row: &EntityValue, field: &str) -> i64 {
    basic_long(row.get(field)).unwrap_or_default()
}

fn basic_long(value: Option<&Value>) -> Option<i64> {
    match moqui_lib::object::basic_convert(value?, "Long").value {
        Value::I64(number) => Some(number),
        _ => None,
    }
}

/// Why `user_id` may not be a presenter's account (plans/archive/Assist-Presenter.md §2.3, D22), or None: it has a
/// password, or one of its own groups (with an open membership; `ALL_USERS`, which every account has, is left to the
/// read fence over the presenter's web session) has an allow or always-allow record of another action than view, or
/// holds a permission. Checked when a presenter profile is stored and again when a session starts, since a group can
/// change.
///
/// # Errors
///
/// When the account, its groups or their records cannot be read.
pub fn view_only_problem(user_id: &str) -> Result<Option<String>, Error> {
    let _guard = disable_authz_guard()?;
    let facade = entity_facade()?;
    let Some(account) = facade
        .find("moqui.security.UserAccount")?
        .eq("userId", Value::string(user_id))
        .use_cache(false)
        .one()?
    else {
        return Ok(Some(format!("there is no user account {user_id}")));
    };
    if !text(&account, "currentPassword").is_empty() {
        return Ok(Some(format!(
            "{user_id} has a password; a presenter's account is a service user with no other way to sign in"
        )));
    }
    let now = super::login::now_value();
    let groups: Vec<String> = facade
        .find("moqui.security.UserGroupMember")?
        .eq("userId", Value::string(user_id))
        .use_cache(false)
        .list()?
        .values()
        .iter()
        .filter(|row| membership_open(row, &now))
        .map(|row| text(row, "userGroupId"))
        .filter(|group| !group.is_empty() && group != "ALL_USERS")
        .collect();
    let checks = load_group_checks(&facade, groups.iter().collect())?;
    if let Some(check) = checks.iter().find(|check| {
        matches!(check.authz_type.as_str(), AUTHZT_ALLOW | AUTHZT_ALWAYS) && check.authz_action != AUTHZA_VIEW
    }) {
        return Ok(Some(format!(
            "{user_id}'s groups grant more than view ({} on {} {}); a presenter's account only reads",
            check.authz_action, check.artifact_type, check.artifact_name
        )));
    }
    for group in &groups {
        let granted = facade
            .find("moqui.security.UserGroupPermission")?
            .eq("userGroupId", Value::string(group))
            .use_cache(false)
            .list()?
            .values()
            .iter()
            .any(|row| membership_open(row, &now));
        if granted {
            return Ok(Some(format!(
                "{user_id}'s group {group} holds permissions; a presenter's account only reads"
            )));
        }
    }
    Ok(None)
}

/// Bounded delegation for an action taken as or on another account (SEC-ADM-05, Identity.js `heldBeyond`): the reason
/// the current user may not act as `user_id`, or None when they may. An account in a privileged group the current user
/// is not in, in a group only the holders of a permission assign (its `CapabilityBundle`'s `delegablePermissionId`)
/// that the current user is neither in nor holds the permission for, or holding through a current group a sealed
/// permission the current user lacks, holds access the current user could not be given. A member of `ADMIN` administers
/// the members of every such bundle.
///
/// # Errors
///
/// When the groups or grants cannot be read.
pub fn held_beyond(user_id: &str) -> Result<Option<String>, Error> {
    let facade = entity_facade()?;
    let now = super::login::now_value();
    let open = |row: &EntityValue| membership_open(row, &now);
    let groups: Vec<String> = {
        let _authz = ExecutionContext::with_current(ExecutionContext::disable_authz);
        facade
            .find("moqui.security.UserGroupMember")?
            .eq("userId", Value::string(user_id))
            .use_cache(false)
            .list()?
            .values()
            .iter()
            .filter(|row| open(row))
            .map(|row| text(row, "userGroupId"))
            .collect()
    };
    let privileged = crate::service::privileged_groups();
    for group in &groups {
        if !crate::service::protected_grants(&facade, group)?.is_empty()
            && (super::withhold::floor_scope().is_some()
                || super::withhold::withheld().is_some_and(|held| !held.artifact_groups.is_empty())
                || (!super::is_in_group(group)? && !super::is_in_group("ADMIN")?))
        {
            return Ok(Some(format!("The account has protected organization access through {group}")));
        }
        if privileged.contains(group) && !super::is_in_group(group)? {
            return Ok(Some(format!(
                "The account is in the privileged group {group}, which you are not in"
            )));
        }
        let delegable = {
            let _authz = ExecutionContext::with_current(ExecutionContext::disable_authz);
            facade
                .find("moqui.security.CapabilityBundle")?
                .eq("userGroupId", Value::string(group))
                .one()?
                .map(|bundle| text(&bundle, "delegablePermissionId"))
                .unwrap_or_default()
        };
        if !delegable.is_empty()
            && !super::has_permission(&delegable)?
            && !super::is_in_group(group)?
            && !super::is_in_group("ADMIN")?
        {
            return Ok(Some(format!(
                "The account is in the group {group}, which only holders of {delegable} assign"
            )));
        }
    }
    let sealed = crate::service::sealed_permissions();
    for group in &groups {
        let grants = {
            let _authz = ExecutionContext::with_current(ExecutionContext::disable_authz);
            facade
                .find("moqui.security.UserGroupPermission")?
                .eq("userGroupId", Value::string(group))
                .use_cache(false)
                .list()?
        };
        for grant in grants.values().iter().filter(|row| open(row)) {
            let permission = text(grant, "userPermissionId");
            if sealed.contains(&permission) && !super::has_permission(&permission)? {
                return Ok(Some(format!(
                    "The account holds the sealed permission {permission}, which you do not"
                )));
            }
        }
    }
    Ok(None)
}

fn text(row: &EntityValue, field: &str) -> String {
    match row.get(field) {
        Some(Value::String(value)) => value.clone(),
        Some(other) if !other.is_null() => moqui_lib::object::to_plain_string(other),
        _ => String::new(),
    }
}

#[cfg(test)]
#[path = "authz_tests.rs"]
mod tests;
