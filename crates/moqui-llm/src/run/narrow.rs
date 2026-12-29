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

//! What a user turned off for agents in Assist settings, applied to the work of a run (plans: assist agent security
//! granularity, phase 2; the core side is `moqui_core::user::withhold`).
//!
//! The drawer, terminal and Code are narrowed ([`narrows`]): an MCP, A2A, chat or job run keeps the user's full
//! authority, as the user chose. A step sets the narrowing with its origin right after its login; the work of the run
//! that does not run on the step's own context takes it along: the parallel reads (on contexts of their own), the sim
//! runs of a preview, the canvas reads and writes of a drawer conversation that the browser asks for
//! ([`on_own_context`]), and the screen session's renders (the host's `AgentLink` reads it from the calling thread).

use std::sync::Arc;

use moqui_lib::error::Error;
use moqui_lib::object::Value;

use crate::prompt::Surface;
use moqui_core::context::{framework_thread, ExecutionContext, ExecutionContextFactory};
use moqui_core::entity::EntityFacade;
use moqui_core::user::withhold::{self, Withheld};

/// Whether a run on `surface` is narrowed by its user's Assist settings: the drawer, terminal and Code.
pub fn narrows(surface: Surface) -> bool {
    matches!(surface, Surface::Drawer | Surface::Tui | Surface::Code)
}

/// The narrowing of a run of `user_id` on `surface`: the user's withheld items on the drawer, terminal and Code, none
/// elsewhere or when the user turned nothing off.
///
/// # Errors
///
/// Returns an error when the user's rows cannot be read: the run must not go on with the user's full authority.
pub fn for_surface(surface: Surface, user_id: &str) -> Result<Option<Arc<Withheld>>, Error> {
    if !narrows(surface) {
        return Ok(None);
    }
    let withheld = withhold::load_withheld(user_id)?;
    Ok((!withheld.is_empty()).then(|| Arc::new(withheld)))
}

/// The narrowing of a run: [`for_surface`] of its surface and acting user, joined with the settings of the user of
/// the narrowed session it was started from (`AgentRun.narrowUserId`), on any surface.
///
/// # Errors
///
/// As [`for_surface`].
pub fn for_run(run: &super::RunRow) -> Result<Option<Arc<Withheld>>, Error> {
    let own = for_surface(run.surface, run.acting_user())?;
    let narrow_user = run.narrow_user_id.as_deref().filter(|user| !user.is_empty());
    let scope = run.narrow_scope.as_deref().filter(|scope| !scope.is_empty());
    if narrow_user.is_none() && scope.is_none() {
        return Ok(own);
    }
    let mut joined = own.map(|own| (*own).clone()).unwrap_or_default();
    if let Some(narrow_user) = narrow_user {
        let started = withhold::load_withheld(narrow_user)?;
        joined.permissions.extend(started.permissions);
        joined.artifact_groups.extend(started.artifact_groups);
        joined.tools.extend(started.tools);
    }
    // started under a narrow credential: every sealed permission but its scope's own (plans/archive/Sealed-Secrets.md §3.6)
    if let Some(scope) = scope {
        joined.permissions.extend(withhold::credential_floor(scope).permissions);
    }
    Ok((!joined.is_empty()).then(|| Arc::new(joined)))
}

/// The scope of the narrow credential the current context's session signed in with (its floor,
/// `moqui_core::user::withhold::floor_scope`), when a run of `user_id` is started from it: a run of another user (a
/// trigger's run-as user) is not narrowed by whoever started it.
pub fn started_scope(user_id: &str) -> Option<String> {
    let current = moqui_core::user::current_user_id().ok().flatten()?;
    if current != user_id {
        return None;
    }
    withhold::floor_scope().filter(|scope| !scope.is_empty())
}

/// `user_id` when a run of theirs started (or a message queued into one) from the current context is narrowed by their
/// settings: the context is `user_id`'s and its session is narrowed, or it works for a run that narrows (a drawer or
/// terminal run, or one carrying `narrowUserId`), whose user may turn something off later. A run of another user (a
/// trigger's run-as user) is not narrowed by whoever fired it. A run that cannot be read counts as narrowing.
pub fn started_narrowed(facade: &EntityFacade, user_id: &str) -> Option<String> {
    let current = moqui_core::user::current_user_id().ok().flatten()?;
    if current.is_empty() || current != user_id {
        return None;
    }
    if withhold::withheld().is_some() {
        return Some(current);
    }
    let run_id = ExecutionContext::with_current(|ec| ec.agent_origin())
        .flatten()
        .and_then(|origin| origin.run_id)?;
    let narrowing = match super::quietly(|| super::load_run(facade, &run_id)) {
        Ok(Some(run)) => narrows(run.surface) || run.narrow_user_id.is_some(),
        Ok(None) => false,
        Err(error) => {
            tracing::error!("agent run {run_id} could not be read, so a run it starts is narrowed: {error}");
            true
        }
    };
    narrowing.then_some(current)
}

/// Input of `user_id` for the open run `run_id` drives it no wider than a run started from the current context would be
/// ([`started_narrowed`], [`started_scope`]): what narrows the context narrows the run from its next step on.
///
/// # Errors
///
/// Returns an error when the run cannot be read or written.
pub fn narrow_by_input(facade: &EntityFacade, run_id: &str, user_id: &str) -> Result<(), Error> {
    if let Some(narrowed) = started_narrowed(facade, user_id) {
        mark_queued(facade, run_id, &narrowed)?;
    }
    if let Some(scope) = started_scope(user_id) {
        mark_scope(facade, run_id, &scope)?;
    }
    Ok(())
}

/// Mark the active run `run_id`, which a message from a narrowed context was queued into, as narrowed by `user_id`'s
/// settings from its next step on (when it is not marked already).
///
/// # Errors
///
/// Returns an error when the run cannot be written.
pub fn mark_queued(facade: &EntityFacade, run_id: &str, user_id: &str) -> Result<(), Error> {
    facade
        .find(super::RUN)?
        .eq("agentRunId", Value::string(run_id))
        .condition(moqui_db::sql::Condition::is_null("narrowUserId"))
        .disable_authz()
        .update_all([("narrowUserId".to_string(), Value::string(user_id))])?;
    Ok(())
}

/// Add the credential scope `scope` to those the active run `run_id` keeps from its next step on.
fn mark_scope(facade: &EntityFacade, run_id: &str, scope: &str) -> Result<(), Error> {
    let run = facade
        .find(super::RUN)?
        .eq("agentRunId", Value::string(run_id))
        .for_update(true)
        .disable_authz()
        .one()?;
    let Some(mut run) = run else {
        return Ok(());
    };
    let kept = crate::text_of(&run, "narrowScope");
    let joined = join_scopes(kept.as_deref(), scope);
    if kept.as_deref() != Some(joined.as_str()) {
        run.set("narrowScope", Value::string(joined));
        run.update(facade)?;
    }
    Ok(())
}

/// The scopes `kept` with those of `scope` added, separated by commas: a run holds the sealed permissions that every one
/// of them holds (`moqui_core::user::signin_core::narrow_allows`).
pub(super) fn join_scopes(kept: Option<&str>, scope: &str) -> String {
    let mut scopes: Vec<&str> = kept
        .unwrap_or_default()
        .split(',')
        .filter(|one| !one.is_empty())
        .collect();
    for one in scope.split(',') {
        if !one.is_empty() && !scopes.contains(&one) {
            scopes.push(one);
        }
    }
    scopes.join(",")
}

/// The narrowing of the run `run_id` ([`for_run`]); none for no such run.
///
/// # Errors
///
/// As [`for_surface`], and when the run cannot be read.
pub fn of_run(facade: &EntityFacade, run_id: &str) -> Result<Option<Arc<Withheld>>, Error> {
    let Some(run) = super::quietly(|| super::load_run(facade, run_id))? else {
        return Ok(None);
    };
    for_run(&run)
}

/// The narrowing of a conversation's work that the browser asks for (its canvas's reads and writes): [`for_surface`]
/// of its surface and user.
///
/// # Errors
///
/// As [`for_surface`].
pub fn of_conversation(surface_enum_id: Option<&str>, user_id: &str) -> Result<Option<Arc<Withheld>>, Error> {
    match surface_enum_id.and_then(Surface::parse) {
        Some(surface) => for_surface(surface, user_id),
        None => Ok(None),
    }
}

/// Run `body` as `username` on a context of its own, with nothing on its artifact stack and authorization on, on a
/// thread of its own, narrowed by `withheld` when given: for work of a narrowed conversation that a browser request
/// asks for, whose own context has the request's frames on its artifact stack already (a narrowing set over them would
/// not reach what they decided), and for a check of what the user may do outside the request's frames.
///
/// # Errors
///
/// Returns an error when the user cannot be logged in, or the thread failed.
pub fn on_own_context<T: Send>(
    factory: &Arc<ExecutionContextFactory>,
    username: &str,
    withheld: Option<Arc<Withheld>>,
    body: impl FnOnce() -> T + Send,
) -> Result<T, Error> {
    // what may only read goes on only reading on its own thread
    let firm = moqui_core::entity::fence::firm_label();
    // and what a narrow credential asks for is as narrow
    let floor_scope = withhold::floor_scope();
    std::thread::scope(|scope| {
        scope
            .spawn(framework_thread(|| {
                let context = factory.new_context();
                let _entered = context.enter();
                let _firm = firm.map(moqui_core::entity::fence::enter_firm);
                {
                    let _authz = context.disable_authz();
                    moqui_core::user::internal_login_user(username).map_err(Error::from)?;
                }
                withhold::set_narrowing(withheld, floor_scope.as_deref());
                Ok(body())
            }))
            .join()
            .unwrap_or_else(|_| Err(Error::new("the narrowed work failed unexpectedly")))
    })
}

/// The username of `user_id`, read with authorization disabled.
///
/// # Errors
///
/// Returns an error when the account cannot be read or has no username.
pub fn username_of(facade: &EntityFacade, user_id: &str) -> Result<String, Error> {
    super::quietly(|| {
        facade
            .find("moqui.security.UserAccount")?
            .eq("userId", Value::string(user_id))
            .disable_authz()
            .one()
    })?
    .and_then(|row| crate::text_of(&row, "username"))
    .ok_or_else(|| Error::new(format!("the user {user_id} has no username")))
}

#[cfg(test)]
#[path = "narrow_tests.rs"]
mod tests;
