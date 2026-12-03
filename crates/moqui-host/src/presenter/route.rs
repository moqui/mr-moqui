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

//! Which node does a session's work (plans/archive/Assist-Presenter.md §2.2): only the node that holds the link to the
//! session's browser worker (its owner, `ownerInstanceId`) can reach its browser. A request, a host's resume, a run's
//! end or an approval may come to any node of a cluster; there the work is asked of the owner over the cluster's
//! `presenter` topic once the caller's transaction commits: the queue's next request (`next`), a paused run's resume
//! (`resume`), the browser closed after the session ended (`end`), and the content tab's new size (`size`). So every
//! run of a session starts and goes on at the owner, and its browser acts are local there.

use std::sync::Arc;

use moqui_core::context::ExecutionContextFactory;
use moqui_core::entity::{EntityFacade, EntityValue};
use serde_json::{json, Value as Json};

use super::services::{in_context, one, text};
use super::SESSION;

/// Whether `owner` (a session's `ownerInstanceId`) is `node`; a row with no owner is any node's.
pub(crate) fn owned_by(owner: &str, node: &str) -> bool {
    owner.is_empty() || owner == node
}

/// Whether this node holds the session's browser worker's link.
pub(crate) fn is_owner(factory: &ExecutionContextFactory, session: &EntityValue) -> bool {
    owned_by(&text(session, "ownerInstanceId"), &super::own_node(factory))
}

/// The cluster message that asks `owner` to do `action` for `session` (and `run`, for `resume`).
pub(crate) fn ask_body(owner: &str, action: &str, session: &str, run: Option<&str>) -> Json {
    json!({ "member": owner, "action": action, "session": session, "run": run })
}

/// Ask the session's owner to do `action`, once the caller's transaction commits (failure tolerant: logged; the owner's
/// minute check closes a browser whose session ended, and a request waits for the next request or resume).
pub(crate) fn ask_owner(facade: &EntityFacade, session: &EntityValue, action: &'static str, run: Option<&str>) {
    let body = ask_body(
        &text(session, "ownerInstanceId"),
        action,
        &text(session, "presenterSessionId"),
        run,
    );
    let send = {
        let facade = facade.clone();
        move || {
            let message = moqui_core::notify::TopicMessage {
                origin_id: moqui_core::notify::origin_id().to_string(),
                message_id: String::new(),
                body,
            };
            if let Err(err) = moqui_core::cluster::publish(&facade, moqui_core::notify::PRESENTER, &message) {
                tracing::error!("Assist presenter: the node of its browser was not asked to {action}: {err}");
            }
        }
    };
    match facade.transactions_for(SESSION) {
        Ok(tx) if tx.in_transaction() => {
            if let Err(err) = tx.on_commit(send) {
                tracing::error!("Assist presenter: the node of its browser will not be asked to {action}: {err}");
            }
        }
        _ => send(),
    }
}

/// The queue of `session_id` moves on: here when this node owns the session, else at its owner.
pub(crate) fn next(factory: &Arc<ExecutionContextFactory>, facade: &EntityFacade, session_id: &str) {
    match one(facade, SESSION, "presenterSessionId", session_id) {
        Ok(Some(session)) if is_owner(factory, &session) => {
            super::services::start_next_here(factory, facade, session_id)
        }
        Ok(Some(session)) => ask_owner(facade, &session, "next", None),
        Ok(None) => {}
        Err(err) => tracing::error!("Assist presenter {session_id}: the queue could not move on: {err}"),
    }
}

/// Listen on the cluster's `presenter` topic for the work other nodes ask of this one, while the factory lives.
pub(crate) fn listen(factory: &Arc<ExecutionContextFactory>) {
    let weak = Arc::downgrade(factory);
    let listener: moqui_core::notify::Listener = Arc::new(move |message| {
        let Some(factory) = weak.upgrade() else {
            return;
        };
        let body = message.body.clone();
        if body.get("member").and_then(Json::as_str) != Some(super::own_node(&factory).as_str()) {
            return;
        }
        // off the bus's thread: the work reads rows, and a resume or a run's start writes them
        let spawned = std::thread::Builder::new()
            .name("moqui-presenter-asked".to_string())
            .spawn(move || act(&factory, &body));
        if let Err(err) = spawned {
            tracing::error!("Assist presenter: a node's ask was not taken: {err}");
        }
    });
    match moqui_core::notify::subscribe(moqui_core::notify::PRESENTER, listener) {
        Ok(subscription) => {
            factory.extension(move |_| Listening {
                _subscription: subscription,
            });
        }
        Err(err) => tracing::error!(
            "Assist presenter: the presenter topic was not subscribed, so another node's work waits: {}",
            err.message()
        ),
    }
}

/// The subscription, kept as long as the factory.
struct Listening {
    _subscription: moqui_core::notify::Subscription,
}

/// Do what another node asked of this one, the session's owner.
fn act(factory: &Arc<ExecutionContextFactory>, body: &Json) {
    let field = |name: &str| body.get(name).and_then(Json::as_str).unwrap_or_default().to_string();
    let (action, session_id) = (field("action"), field("session"));
    let done = in_context(factory, |facade| {
        let Some(session) = one(facade, SESSION, "presenterSessionId", &session_id)? else {
            return Ok(());
        };
        if !is_owner(factory, &session) {
            return Ok(());
        }
        match action.as_str() {
            "next" => super::services::start_next_here(factory, facade, &session_id),
            "end" => super::services::end_on_worker(&session),
            "size" => super::services::apply_size(facade, &session),
            "resume" => {
                let run = field("run");
                // only a run of this session's requests
                let of_session = one(facade, super::REQUEST, "agentRunId", &run)?
                    .is_some_and(|request| text(&request, "presenterSessionId") == session_id);
                if !of_session {
                    tracing::warn!("Assist presenter {session_id}: run {run} is not one of its requests; not resumed");
                    return Ok(());
                }
                if let Err(err) = moqui_llm::presenter::resume(factory, &run) {
                    tracing::error!("Assist presenter {session_id}: run {run} was not resumed: {err}");
                }
            }
            other => tracing::warn!("Assist presenter {session_id}: a node asked {other}, which is not known"),
        }
        Ok(())
    });
    if let Err(err) = done {
        tracing::error!("Assist presenter {session_id}: what another node asked was not done: {err}");
    }
}

#[cfg(test)]
#[path = "route_tests.rs"]
mod tests;
