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

//! Delegated calls (plans/archive/Edge-Node.md §5.2). On an edge node the service facade hands a synchronous call of a
//! service the conf lists (`<edge><delegate service=".."/>`) to the link (`crate::service::call::sync_with`, which
//! checks authorization first when the edge node has the service's definition): the parameters and the caller's
//! identity go as JSON data, and the local node's result or errors come back. On the local node [`run`] runs it as the
//! user `_EDGE_`, with authorization, and only when its own conf lists the service too.
//!
//! An all-in-one node (§10, E12) delegates a listed service only for a paired node's item, inside an
//! [`super::owner::with`] scope naming that node, and sends it down that node's link; for the server's own items the
//! same service runs here.

use std::collections::BTreeMap;
use std::sync::Arc;

use moqui_lib::json::{from_json, parameters_from_json, to_json};
use moqui_lib::object::Value;

use super::{DelegateAnswer, DelegateCall, OFFLINE};
use crate::context::{Error, ExecutionContext, ExecutionContextFactory};
use crate::transaction::TransactionAttribute;

/// The user a local node runs delegated calls and queued items as (framework/data/EdgeSetupData.xml).
pub const EDGE_USERNAME: &str = "_edge_";

/// The parameter a delegated service declares to read who called it on the edge node: a map of `username` and
/// `userId`.
pub const CALLER_PARAMETER: &str = "edgeCaller";

/// Parameters that never cross the link, and that the local node drops if they do: a login's credentials, and the
/// caller, which the local node sets from the call's caller data. Any other `auth` name ([`is_auth_name`]) and any
/// `_` name are dropped too.
const NOT_SENT: [&str; 5] = [
    "authUsername",
    "authPassword",
    "authUserAccount",
    "authTenantId",
    CALLER_PARAMETER,
];

/// Whether `name` is a login parameter of the service facade's kind: `auth` then an upper case letter
/// (`authUsername`, `authUserAccount`), or `auth` alone. `author` is not.
fn is_auth_name(name: &str) -> bool {
    name.strip_prefix("auth")
        .is_some_and(|rest| rest.is_empty() || rest.starts_with(|ch: char| ch.is_ascii_uppercase()))
}

/// Whether a parameter may cross the link: never credentials, a caller, or the service facade's own `_` names.
fn crosses(name: &str) -> bool {
    !NOT_SENT.contains(&name) && !is_auth_name(name) && !name.starts_with('_')
}

/// A call that is to run on a paired local node: its conf entry, and the node.
#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) struct Delegated {
    pub entry: super::conf::Delegate,
    /// The paired node it goes to: on an all-in-one node the scope's; on a dedicated edge node the scope's when one is
    /// set (a call for an item of the node whose link named it, E12), else `None`, which goes to the only node linked.
    pub node: Option<Arc<str>>,
}

/// The call of `name` (canonical) to run on a paired local node, when it is one; `None` for any other call, which
/// runs here as usual.
/// - On a dedicated edge node: every call of a service its conf lists; to the paired node of an
///   [`super::owner::with`] scope when one is set, so that with several nodes linked a call for one node's item (its
///   SIP call, its room) goes down that node's link.
/// - On an all-in-one node: a call of a listed service inside an [`super::owner::with`] scope of a paired node; the
///   server's own items run here.
///
/// Only synchronous calls are delegated: an async call or a scheduled job of a listed service runs on the node that
/// queued it.
pub(crate) fn listed(name: &str) -> Option<Delegated> {
    if !super::conf::delegating() {
        return None;
    }
    let factory = ExecutionContext::with_current(|ctx| Arc::clone(ctx.factory()))?;
    let settings = super::settings(&factory);
    let node = if settings.edge_node() {
        match super::owner::scoped() {
            Some(super::owner::Owner::Paired(node)) => Some(node),
            Some(super::owner::Owner::Own) | None => None,
        }
    } else if settings.all_in_one() {
        match super::owner::scoped() {
            Some(super::owner::Owner::Paired(node)) => Some(node),
            Some(super::owner::Owner::Own) | None => return None,
        }
    } else {
        return None;
    };
    let entry = settings.delegate(name).cloned()?;
    Some(Delegated { entry, node })
}

/// Whether `name`, a service that a paired node's message named, may be called for that node: only one this node's conf
/// delegates, which then runs on that node ([`sync_delegated`]). A name from another server is never reason enough to
/// run a service here.
pub fn delegates_name(factory: &ExecutionContextFactory, name: &str) -> bool {
    super::settings(factory).delegates(&crate::service::call::canonical(name))
}

/// [`crate::service::sync`] of a service that a paired node's message named, inside that node's [`super::owner::with`]
/// scope: it runs on that node. A call of a service that is not delegated would run here (see [`listed`]), so it is an
/// error.
///
/// # Errors
/// The service is not delegated, or its call failed.
pub fn sync_delegated(name: &str, parameters: &BTreeMap<String, Value>) -> Result<BTreeMap<String, Value>, Error> {
    if listed(&crate::service::call::canonical(name)).is_none() {
        return Err(Error::new(format!(
            "{name} is not a delegated service of this node, so it is not called for a paired node"
        )));
    }
    crate::service::sync(name, parameters)
}

/// [`crate::service::sync`] of a service that an engine calls about an item, inside the [`super::owner::with`] scope of
/// the item's owner: for a paired node's item only a delegated service, which runs on that node ([`sync_delegated`]), as
/// its ids are that node's; for the server's own item as any call.
///
/// # Errors
/// The item is a paired node's and the service is not delegated, or its call failed.
pub fn sync_for_owner(name: &str, parameters: &BTreeMap<String, Value>) -> Result<BTreeMap<String, Value>, Error> {
    match super::owner::scoped() {
        Some(super::owner::Owner::Paired(_)) => sync_delegated(name, parameters),
        Some(super::owner::Owner::Own) | None => crate::service::sync(name, parameters),
    }
}

/// Send a delegated call of `name` to the node of `delegated` and wait for its answer: its result, or its errors added
/// to this context's messages. The caller's transaction, if any, stays open while it waits (at most the link's answer
/// timeout, 60 s).
pub(crate) fn send(
    name: &str,
    parameters: &BTreeMap<String, Value>,
    delegated: &Delegated,
) -> Result<BTreeMap<String, Value>, Error> {
    let call = DelegateCall {
        service: name.to_string(),
        parameters: parameters_json(parameters),
        caller: caller_json(),
        operation_id: crate::entity::uuid_v4().map_err(Error::from)?,
        timeout: delegated.entry.timeout,
        node: delegated.node.as_deref().map(str::to_string),
    };
    let link = super::link().map_err(|_| Error::new(format!("{OFFLINE}: this host has no edge link")))?;
    let answer = link.delegate(&call).map_err(Error::from)?;
    record_errors(&answer);
    // with its errors the result is what the service returned beside them (a refusal's reasonCode), as on this node
    Ok(result_map(&answer.result))
}

/// The errors of the local node's answer, added to this context's messages: a fault there stays one here (MD5-5), so a
/// web answer with it is a 500 a client retries, and a sign-in or an authorization refusal stays one (a 401 or 403 a
/// client holds); an error with no class (a node from before MD5-5) is a fault, the 500 it was answered with then.
fn record_errors(answer: &DelegateAnswer) {
    if answer.errors.is_empty() {
        return;
    }
    ExecutionContext::with_current(|ctx| {
        let mut messages = ctx.message();
        for (index, error) in answer.errors.iter().enumerate() {
            // its class; an error with no class a fault, and so is a sign-in or an authorization refusal (a node of the
            // last round sent them): the call ran as _EDGE_, not as the end user
            let class = as_edge(
                answer
                    .classes
                    .get(index)
                    .copied()
                    .unwrap_or(crate::context::ErrorClass::Fault),
            );
            messages.add_classed(error.clone(), class);
        }
    });
}

/// The class an error of a delegated call keeps (MD5-5). The local node runs it as `_EDGE_`, so a sign-in or an
/// authorization refusal there is about that node's configuration (`_EDGE_`'s grants), not the end user's session: a
/// fault, which the operator fixes and a client tries again, never a 401 or 403 that holds the user's outbox for a sign-in.
pub(crate) fn as_edge(class: crate::context::ErrorClass) -> crate::context::ErrorClass {
    use crate::context::ErrorClass;
    match class {
        ErrorClass::AuthenticationRequired | ErrorClass::Unauthorized => ErrorClass::Fault,
        other => other,
    }
}

/// The classes of a local node's answer from what the link carried (MD5-5): its `classes` by name when it sent one for
/// each error, else its `faults` (a node of the first MD5-5 round: a fault or a refusal), else none (a node from before,
/// whose errors [`record_errors`] takes as faults).
pub fn reply_classes(errors: &[String], classes: &[String], faults: &[bool]) -> Vec<crate::context::ErrorClass> {
    use crate::context::ErrorClass;
    if classes.len() == errors.len() {
        return classes
            .iter()
            .map(|name| ErrorClass::from_name(name).unwrap_or(ErrorClass::Fault))
            .collect();
    }
    faults
        .iter()
        .map(|fault| if *fault { ErrorClass::Fault } else { ErrorClass::Refusal })
        .collect()
}

/// The parameters as a JSON object, without credentials, a caller, or `_` names.
pub fn parameters_json(parameters: &BTreeMap<String, Value>) -> serde_json::Value {
    let object: serde_json::Map<String, serde_json::Value> = parameters
        .iter()
        .filter(|(name, _)| crosses(name))
        .map(|(name, value)| (name.clone(), to_json(value)))
        .collect();
    serde_json::Value::Object(object)
}

/// On the local node, the parameters of a delegated call as the service gets them: whatever the edge node sent, less
/// any credentials, caller or `_` name (so nothing it sends can change the user the call runs as), plus the caller
/// as data.
pub(crate) fn received_parameters(call: &DelegateCall) -> BTreeMap<String, Value> {
    let mut parameters: BTreeMap<String, Value> = match parameters_from_json(&call.parameters) {
        Value::Map(entries) => entries.into_iter().collect(),
        _ => BTreeMap::new(),
    };
    parameters.retain(|name, _| crosses(name));
    parameters.insert(CALLER_PARAMETER.to_string(), parameters_from_json(&call.caller));
    parameters
}

/// The current user as data: `username` and `userId`, null when no one is logged in.
fn caller_json() -> serde_json::Value {
    let username = crate::user::current_username().ok().flatten();
    let user_id = crate::user::session::current_user_id().ok().flatten();
    serde_json::json!({"username": username, "userId": user_id})
}

/// A JSON object as a service's result map; anything else is no result.
pub fn result_map(json: &serde_json::Value) -> BTreeMap<String, Value> {
    match from_json(json) {
        Value::Map(entries) => entries.into_iter().collect(),
        _ => BTreeMap::new(),
    }
}

/// On a local node, run a delegated call as `_EDGE_` on this thread (a request worker with a fresh context): refused
/// on a node that takes links (the edge end runs none), unless this node's conf lists the service, and run with
/// authorization, so `_EDGE_`'s grants must cover it too.
pub fn run(factory: &ExecutionContextFactory, call: &DelegateCall) -> DelegateAnswer {
    // why the call did not run or failed: a fault (the node or its wait failed, so the call may go again), unless
    // `refusal` says this node will not run it
    let refused = |message: String| DelegateAnswer {
        result: serde_json::Value::Null,
        errors: vec![message],
        classes: vec![crate::context::ErrorClass::Fault],
    };
    let refusal = |message: String| DelegateAnswer {
        result: serde_json::Value::Null,
        errors: vec![message],
        classes: vec![crate::context::ErrorClass::Refusal],
    };
    let settings = super::settings(factory);
    if settings.takes_links() {
        return refusal("this node is an edge node; it runs no delegated calls".to_string());
    }
    let service = crate::service::call::canonical(&call.service);
    if !settings.delegates(&service) {
        tracing::warn!(
            "Edge link: refused a delegated call of {}, which this node's edge conf does not list (operation {})",
            call.service,
            call.operation_id
        );
        return refusal(format!("{} is not a delegated service on this node", call.service));
    }
    // the edge node waits only so long (E8: routing a call while it rings): no work starts past that, and work that
    // ran past it is rolled back below, so a call the edge node gave up on leaves nothing behind (a ringing session, a
    // dial)
    let deadline = call
        .timeout
        .map(|budget| std::time::Instant::now() + budget.saturating_sub(DEADLINE_MARGIN));
    let late = || deadline.is_some_and(|deadline| std::time::Instant::now() >= deadline);
    if late() {
        tracing::warn!(
            "Edge link: a delegated call of {} came past its deadline, not run",
            call.service
        );
        return refused(format!("{OFFLINE}: the edge node stopped waiting for {}", call.service));
    }
    if let Err(err) = crate::user::internal_login_user(EDGE_USERNAME) {
        tracing::error!("Edge link: the delegate user {EDGE_USERNAME} could not log in: {err}");
        return refused("this node's delegate user is not available".to_string());
    }
    let parameters = received_parameters(call);
    tracing::debug!(
        "Edge link: delegated call of {} (operation {})",
        call.service,
        call.operation_id
    );
    let Some(budget) = call.timeout else {
        return answer_of(crate::service::sync(&service, &parameters));
    };
    let Some(facade) = factory.entity() else {
        return refused("this node has no entity facade".to_string());
    };
    let transactions = match facade.default_transactions() {
        Ok(transactions) => transactions,
        Err(err) => return refused(err.to_string()),
    };
    let mut outcome = None;
    let ran = transactions.run(TransactionAttribute::UseOrBegin, Some(budget), || {
        let called = crate::service::sync(&service, &parameters);
        let failed = called.is_err()
            || ExecutionContext::with_current(|ctx| !ctx.message().errors().is_empty()).unwrap_or(false);
        let past = late();
        outcome = Some(called);
        if past {
            Err(moqui_lib::error::Error::new("past the edge node's deadline"))
        } else if failed {
            Err(moqui_lib::error::Error::new("the delegated call failed"))
        } else {
            Ok(())
        }
    });
    if late() {
        tracing::warn!(
            "Edge link: a delegated call of {} ran past its deadline and was rolled back (operation {})",
            call.service,
            call.operation_id
        );
        return refused(format!("{OFFLINE}: the edge node stopped waiting for {}", call.service));
    }
    match (outcome, ran) {
        (Some(called), Ok(())) => answer_of(called),
        // its errors rolled it back, and go back as they are; with none, its commit failed (a fault), never a success
        (Some(called @ Ok(_)), Err(err)) => {
            let errors = ExecutionContext::with_current(|ctx| !ctx.message().errors().is_empty()).unwrap_or(false);
            if errors {
                answer_of(called)
            } else {
                refused(format!("the delegated call of {} did not commit: {err}", call.service))
            }
        }
        (Some(Err(err)), Err(_)) => failed(&err),
        (None, Err(err)) => refused(err.to_string()),
        (None, Ok(())) => refused("the delegated call did not run".to_string()),
    }
}

/// How much sooner than the edge node the local node gives up on a delegated call, for the answer's way back.
const DEADLINE_MARGIN: std::time::Duration = std::time::Duration::from_millis(500);

/// A service's answer to the edge node: its result with the errors it added (a refusal's reasonCode beside its
/// error, E8, which a caller such as the SIP engine tells apart), or why it failed.
fn answer_of(called: Result<BTreeMap<String, Value>, Error>) -> DelegateAnswer {
    match called {
        Ok(result) => {
            let (errors, classes) = ExecutionContext::with_current(|ctx| {
                let messages = ctx.message();
                (
                    messages.errors().to_vec(),
                    messages.classes().iter().copied().map(as_edge).collect(),
                )
            })
            .unwrap_or_default();
            let object: serde_json::Map<String, serde_json::Value> = result
                .iter()
                .map(|(name, value)| (name.clone(), to_json(value)))
                .collect();
            DelegateAnswer {
                result: serde_json::Value::Object(object),
                errors,
                classes,
            }
        }
        Err(err) => failed(&err),
    }
}

/// The answer of a call that failed with `err`, of its class as a delegated call keeps it ([`as_edge`]): a refusal or a
/// fault (MD5-5).
fn failed(err: &Error) -> DelegateAnswer {
    DelegateAnswer {
        result: serde_json::Value::Null,
        errors: vec![err.message().to_string()],
        classes: vec![as_edge(crate::context::ErrorClass::of(err.kind()))],
    }
}

#[cfg(test)]
#[path = "delegate_tests.rs"]
mod tests;
