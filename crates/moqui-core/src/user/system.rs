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

//! The system scope (Commerce F72): `ec.artifactExecution.runAsSystem(body)` and its Rust form [`as_system`], which run
//! work with no user and authorization off in a fresh execution context sharing the caller's transaction, and the rule
//! that keeps it to a service's own code (docs/security/Attack-Surface-Web.md, "The system scope"). The scope of a
//! login, `ec.artifactExecution.runAsLogin(username, body)`, is the same fresh context with authorization on
//! ([`in_own_scope`]) and is kept to the same callers. A login of the caller in either is as narrow as the caller is (an
//! access token's scope, what they turned off for agents). The login that `runAsLogin` makes is so for another user too;
//! one that the body of `runAsSystem` makes of another user is whole.

use crate::context::{Error, ErrorKind, ExecutionContext};

/// Run `work` as the system: in a fresh context of its own, entered on this thread, with no user and authorization off.
/// It shares the caller's transaction (the transaction is the thread's), effective time and agent origin, but not the
/// caller's user, visit, authorization or artifact stack. The caller's context comes back when `work` returns, throws or
/// panics (the guards drop in reverse order), and what `work` added to the messages and errors is moved to the caller's.
/// Rust code calls this directly; a script reaches it only through `ec.artifactExecution.runAsSystem(body)`, which first
/// requires [`system_scope_allowed`].
///
/// # Errors
///
/// Returns an error when no context is entered.
pub fn as_system<T>(work: impl FnOnce() -> T) -> Result<T, Error> {
    in_own_scope(|| {
        let _authz = ExecutionContext::with_current(ExecutionContext::disable_authz);
        work()
    })
}

/// Run `work` in a fresh context of its own as [`as_system`] does, but with authorization on: with no user until `work`
/// logs one in, and with nothing of the caller's artifact stack to inherit, so what it does is authorized by the
/// records of that user alone. The scope keeps what narrows its caller, for a login of the caller in it
/// ([`super::session::set_user`]).
///
/// # Errors
///
/// Returns an error when no context is entered.
pub(crate) fn in_own_scope<T>(work: impl FnOnce() -> T) -> Result<T, Error> {
    let (factory, effective_time, agent_origin, narrowed_callers) = ExecutionContext::with_current(|ec| {
        (
            std::sync::Arc::clone(ec.factory()),
            ec.effective_time(),
            ec.carried_origin(),
            ec.session().narrowed_callers(),
        )
    })
    .ok_or_else(|| Error::new("runAsSystem and runAsLogin need an execution context"))?;
    let scope = factory.new_context();
    scope.set_effective_time(effective_time);
    scope.set_agent_origin(agent_origin);
    scope.session().enter_scope(narrowed_callers);
    let result = {
        let _entered = scope.enter();
        work()
    };
    let held = std::mem::take(&mut *scope.message());
    ExecutionContext::with_current(|ec| ec.message().absorb(held));
    Ok(result)
}

/// Whether a script may call `member` (`runAsSystem`, `runAsLogin`) here: only from a service's own code (the top artifact frame is a
/// service's, with no screen render begun since), never from a screen's widget expressions, actions or transitions, a
/// REST resource or a web script outside a service. A remote or REST caller reaches it only through a service whose
/// own code calls it.
///
/// # Errors
///
/// Returns an error naming the rule when the call is refused.
pub(crate) fn system_scope_allowed(member: &str) -> Result<(), Error> {
    if ExecutionContext::with_current(ExecutionContext::in_service_body).unwrap_or(false) {
        return Ok(());
    }
    Err(Error::of_kind(
        ErrorKind::Unauthorized,
        format!("{member} is only available to a service's own code, not to a screen, a widget expression or a REST resource"),
    ))
}

#[cfg(test)]
#[path = "system_tests.rs"]
mod tests;
