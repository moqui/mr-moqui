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

//! Synchronous service call.

#[path = "status_check.rs"]
mod status_check;

use status_check::check_status;

use std::collections::{BTreeMap, BTreeSet};
use std::sync::Arc;

use moqui_db::json_field::JsonKey;
use moqui_db::model::{EntityDefinition, KeyMap};
use moqui_lib::error::Error as LibError;
use moqui_lib::object::{is_empty, Value};
use moqui_lib::sync::{lock, read, write};

use super::define::{Authenticate, ServiceDef, ServiceKind};
use super::queued_authz::{Caller, Proof};
use super::util::has_error;
use super::validate;
use crate::context::{AnonymousAccess, AnonymousLogin, Authz, Error, ExecutionContext, Tarpit};
use crate::entity::{EntityFacade, EntityValue};
use crate::transaction::TransactionAttribute;

/// Per-call overrides of the service definition, set by the call builder.
#[derive(Clone, Debug, Default)]
pub struct CallOptions {
    pub disable_authz: bool,
    pub ignore_transaction: Option<bool>,
    pub require_new_transaction: Option<bool>,
    pub use_transaction_cache: Option<bool>,
    pub timeout: Option<std::time::Duration>,
    /// `multi(true)`: one call for each row of `name_N` parameters, as a multi form-list posts them.
    pub multi: bool,
    /// `softValidate(true)`: input that fails validation is reported as danger messages, not errors, and the service
    /// does not run, as Java's.
    pub soft_validate: bool,
    /// `ignorePreviousError(true)`: errors already in the message facade are set aside while the service runs, so it
    /// runs anyway, and come back after it.
    pub ignore_previous_error: bool,
    /// `noRememberParameters()`: the artifact hit does not keep the parameters.
    pub no_remember_parameters: bool,
    /// Opt-in public/protocol boundary: retain typed failures instead of converting them to result messages.
    pub throw_on_error: bool,
    /// A rollback of this call will be retried (a scheduled job's run): its operation's outcome is `retry`, not
    /// `rollback` (plans/archive/Monitoring.md, Later: Business operations).
    pub operation_retry: bool,
    /// `generic()`: a call of a service a request or a stored row names, not one the framework's own code makes: Tools ›
    /// Service Run, a `ServiceJob`'s run and an agent's service tool. Its entity-auto write refuses an entity no
    /// generic write takes and an account's password or identity change, as Service REST and the other generic tools do
    /// and as a record nested in any call does (`run_entity`, [`generic_entity_refusal`], [`account_write_refusal`]); a
    /// defined service, which checks its own permissions, runs as any call does, and so do the entity-auto calls it makes.
    pub generic: bool,
    /// The parameters are of another than the code that makes the call, as an agent's of a tool: its entity-auto write, and
    /// each record nested in it, takes only the custom fields the user may change, as a request's own call does
    /// ([`custom_field_refusal`]). The entity itself is not refused, as `generic` does it: whoever offered the service
    /// chose it.
    pub on_behalf: bool,
}

impl CallOptions {
    fn attribute(&self, base: TransactionAttribute) -> TransactionAttribute {
        let base_new = matches!(
            base,
            TransactionAttribute::ForceNew | TransactionAttribute::ForceCache | TransactionAttribute::IgnoreSuspend
        );
        let new = self.require_new_transaction.unwrap_or(base_new);
        // As Java: ignore stops the begin and force-new the join, independently.
        let ignore = self.ignore_transaction == Some(true)
            || matches!(base, TransactionAttribute::Ignore | TransactionAttribute::IgnoreSuspend);
        if ignore {
            return if new {
                TransactionAttribute::IgnoreSuspend
            } else {
                TransactionAttribute::Ignore
            };
        }
        let base_cache = matches!(base, TransactionAttribute::Cache | TransactionAttribute::ForceCache);
        let cache = self.use_transaction_cache.unwrap_or(base_cache);
        match (new, cache) {
            (false, false) => TransactionAttribute::UseOrBegin,
            (true, false) => TransactionAttribute::ForceNew,
            (false, true) => TransactionAttribute::Cache,
            (true, true) => TransactionAttribute::ForceCache,
        }
    }
}

/// Run `name` on a service worker and return at once. The worker has its own execution context and
/// acts as the current user. A failure is logged there. If the worker queue is full the call is
/// stored as a one-shot service job instead.
///
/// # Errors
///
/// Returns an error when there is no execution context, the pool is not running, or a full queue
/// cannot store the call.
pub fn async_call(name: &str, parameters: &BTreeMap<String, Value>) -> Result<(), Error> {
    let factory = super::pool::capture_factory()?;
    factory.service_pools().submit(&canonical(name), parameters)
}

/// Run `name` on a service worker and wait for its out parameters. [`start_future`] returns without waiting.
///
/// # Errors
///
/// Returns the errors of [`sync`], or an error when the worker queue is full.
pub fn call_future(name: &str, parameters: &BTreeMap<String, Value>) -> Result<BTreeMap<String, Value>, Error> {
    let factory = super::pool::capture_factory()?;
    factory.service_pools().call_future(&canonical(name), parameters)
}

/// Start `name` on a service worker and return a handle for its out parameters. Like
/// [`call_future`], a full queue is an error at once.
///
/// # Errors
///
/// Returns an error when there is no execution context, the pool is not running, or the queue is full.
pub fn start_future(name: &str, parameters: &BTreeMap<String, Value>) -> Result<ServiceFuture, Error> {
    let factory = super::pool::capture_factory()?;
    let receiver = factory.service_pools().submit_future(&canonical(name), parameters)?;
    Ok(ServiceFuture { receiver, done: None })
}

/// A started service call. Java's `Future<Map>` from `callFuture`.
pub struct ServiceFuture {
    receiver: super::pool::CallReceiver,
    done: Option<Result<BTreeMap<String, Value>, Error>>,
}

impl ServiceFuture {
    fn settle(&mut self, wait: Option<std::time::Duration>) -> Result<bool, Error> {
        if self.done.is_some() {
            return Ok(true);
        }
        let received = match wait {
            None => Some(super::pool::receive(&self.receiver)),
            Some(limit) if limit.is_zero() => match self.receiver.try_recv() {
                Ok(result) => Some(result),
                Err(std::sync::mpsc::TryRecvError::Empty) => None,
                Err(std::sync::mpsc::TryRecvError::Disconnected) => {
                    Some(Err(Error::new("service worker pool is not running")))
                }
            },
            Some(limit) => match self.receiver.recv_timeout(limit) {
                Ok(result) => Some(result),
                Err(std::sync::mpsc::RecvTimeoutError::Timeout) => None,
                Err(std::sync::mpsc::RecvTimeoutError::Disconnected) => {
                    Some(Err(Error::new("service worker pool is not running")))
                }
            },
        };
        self.done = received;
        Ok(self.done.is_some())
    }

    /// Whether the call has finished, successfully or not.
    pub fn is_done(&mut self) -> bool {
        self.settle(Some(std::time::Duration::ZERO)).unwrap_or(false)
    }

    /// Wait for the out parameters; with a limit, `Ok(None)` means it was not done in time.
    ///
    /// # Errors
    ///
    /// Returns the service's own error when the call failed.
    pub fn get(&mut self, limit: Option<std::time::Duration>) -> Result<Option<BTreeMap<String, Value>>, Error> {
        if !self.settle(limit)? {
            return Ok(None);
        }
        match &self.done {
            Some(Ok(out)) => Ok(Some(out.clone())),
            Some(Err(err)) => Err(Error::new(err.message().to_string())),
            None => Ok(None),
        }
    }
}

/// Run `name` and return its out parameters. `create-entity` is `create#entity`.
///
/// As Java's `call()`, a failure of the service's body or of its commit is not an error of the call: its message and
/// causes are recorded in the message facade, the transaction rolls back, and the results come back as they were, empty
/// when the body failed. Callers read the message facade, as Java's read `hasError()`; [`sync_checked`] does that for
/// Rust code that needs a `Result`.
///
/// # Errors
///
/// Returns an error for what Java throws: an unknown or interface service, a call that needs a logged-in user, a held
/// semaphore, a failing pre-validate or pre-auth rule, and an authorization failure, in the body too.
pub fn sync(name: &str, parameters: &BTreeMap<String, Value>) -> Result<BTreeMap<String, Value>, Error> {
    sync_with(name, parameters, &CallOptions::default())
}

/// [`sync_with`] for Rust code that needs a `Result`: the errors the call recorded in the message facade are an error
/// here too, with their text. They stay in the message facade.
///
/// Every error recorded since the call began counts, a nested call's too: a service the body calls without
/// `throwOnError` that fails records its failure by its kind and the body goes on, so its text (a database error's
/// among them) is in this error. With `throwOnError` the error is Unprocessable only when every one of those errors is
/// a refusal; a nested call's fault (a failed statement, a lost connection) keeps it a general error, a 500 a client
/// retries (OF3's fifth review, MD5-5).
///
/// # Errors
///
/// Returns the errors of [`sync`], and the errors the call recorded.
pub fn sync_checked(
    name: &str,
    parameters: &BTreeMap<String, Value>,
    options: &CallOptions,
) -> Result<BTreeMap<String, Value>, Error> {
    let mark = ExecutionContext::with_current(|ctx| ctx.message().error_mark());
    let results = sync_with(name, parameters, options)?;
    let (errors, class) = mark
        .and_then(|mark| {
            ExecutionContext::with_current(|ctx| {
                let messages = ctx.message();
                (messages.errors_since(mark), messages.class_since(mark))
            })
        })
        .unwrap_or_default();
    if errors.is_empty() {
        Ok(results)
    } else {
        // Unprocessable when the errors are all refusals; a sign-in or a permission refusal keeps its kind (a 401 a
        // client holds for a sign-in, a 403 with its reason it fails as not allowed); a fault among them stays a general
        // error (MD5-5)
        use crate::context::ErrorClass;
        Err(match class {
            Some(ErrorClass::Refusal) if options.throw_on_error => {
                Error::of_kind(crate::context::ErrorKind::Unprocessable, errors.join("\n"))
            }
            Some(class @ (ErrorClass::AuthenticationRequired | ErrorClass::Unauthorized)) if options.throw_on_error => {
                Error::of_kind(class.kind(), errors.join("\n"))
            }
            _ => Error::new(errors.join("\n")),
        })
    }
}

/// The multi call of Java's `ServiceCallSyncImpl`: for each row `N` (from 0, until a row has none of the in-parameters
/// as `name_N`), the service is called with that row's values, then the plain parameters and the results so far for the
/// rest. In a call a screen transition makes, a row takes only what [`TransitionRows`] allows. With `_useRowSubmit` (or
/// `_useRowSubmit_N`) only rows with `_rowSubmit_N` run. All rows run in one transaction, which an error rolls back; the
/// first error stops the rows. The results of the rows are merged.
///
/// # Errors
///
/// Returns the errors of [`sync`] for a row, and an error of the transaction around the rows.
pub fn sync_multi(
    name: &str,
    parameters: &BTreeMap<String, Value>,
    options: &CallOptions,
) -> Result<BTreeMap<String, Value>, Error> {
    // the transition's rule is for this call only: the services the rows call see none (RowsAside)
    let aside = RowsAside::take();
    let rows = aside.0.clone();
    let takes = |parameter: &str| rows.as_ref().is_none_or(|rows| rows.takes(parameter));
    let name = canonical(name);
    let in_names: Vec<String> = match service_in_parameter_names(&name) {
        Some(names) => names,
        None => match entity_auto_noun(&name) {
            Some(entity) => current_facade()
                .and_then(|facade| {
                    facade
                        .with_entity(&entity, |def, _, _| {
                            Ok(def.field_names().into_iter().map(str::to_string).collect())
                        })
                        .ok()
                })
                .unwrap_or_default(),
            None => Vec::new(),
        },
    };
    let facade = current_facade().ok_or_else(|| Error::new("no entity facade is installed"))?;
    let entity = entity_auto_noun(&name).unwrap_or_else(|| ServiceDef::semaphore_entity().to_string());
    let tx = facade.transactions_for(&entity)?;
    let single = CallOptions {
        multi: false,
        ..options.clone()
    };
    let flag = |key: &str| parameters.get(key).map(moqui_lib::object::to_plain_string).as_deref() == Some("true");
    let mut result: BTreeMap<String, Value> = BTreeMap::new();
    let outcome = tx.run(TransactionAttribute::UseOrBegin, None, || {
        for index in 0.. {
            let mut row: BTreeMap<String, Value> = BTreeMap::new();
            let mut found = false;
            for parameter in &in_names {
                if let Some(value) = parameters.get(&format!("{parameter}_{index}")) {
                    found = true;
                    if takes(parameter) {
                        row.insert(parameter.clone(), value.clone());
                    }
                }
            }
            if !found {
                break;
            }
            if (flag("_useRowSubmit") || flag(&format!("_useRowSubmit_{index}")))
                && !flag(&format!("_rowSubmit_{index}"))
            {
                continue;
            }
            for parameter in &in_names {
                if row.get(parameter).is_some_and(|value| !is_empty(value)) {
                    continue;
                }
                if let Some(value) = parameters.get(parameter).filter(|value| !is_empty(value)) {
                    row.insert(parameter.clone(), value.clone());
                } else if let Some(value) = result.get(parameter).filter(|value| !is_empty(value)) {
                    row.insert(parameter.clone(), value.clone());
                }
            }
            let produced = sync_with(&name, &row, &single)?;
            result.extend(produced);
            if has_error() {
                break;
            }
        }
        if has_error() && tx.in_transaction() {
            tx.set_rollback_only(format!("Error message found running service {name} in multi mode"))?;
        }
        Ok(())
    });
    match outcome {
        Ok(()) => Ok(result),
        // The rows' errors are messages; the rollback they cause is not a failure of the call.
        Err(_) if has_error() => Ok(result),
        Err(err) => Err(err.into()),
    }
}

/// What a multi call a screen transition makes may take from the posted `<name>_<N>` rows (SEC-RTE-81). Java takes a
/// row's value before the plain one, so on a screen that pins an id (`userId` from `ec.user.userId` in always-actions)
/// a posted `userId_0` replaced it. The screen layer gives this for the transition's run ([`with_transition_rows`]),
/// from its definitions, not from the values: a row value is taken only for a row field of a multi form of the screen
/// that posts to the transition, and never for a name the screen set apart from the request.
#[derive(Clone, Debug, Default)]
pub struct TransitionRows {
    /// The row fields of the screen's multi forms that post to the transition; None when no multi form of the screen
    /// posts to it or a form's fields are not known (`auto-fields-*`), so any in-parameter is a row field.
    pub fields: Option<BTreeSet<String>>,
    /// The names the screens of the path and the transition set apart from the request: always-actions `set` fields,
    /// `parameter`s with a `from` or `value`. A row keeps their plain values.
    pub pinned: BTreeSet<String>,
}

impl TransitionRows {
    fn takes(&self, parameter: &str) -> bool {
        !self.pinned.contains(parameter) && self.fields.as_ref().is_none_or(|fields| fields.contains(parameter))
    }
}

thread_local! {
    static TRANSITION_ROWS: std::cell::RefCell<Option<std::rc::Rc<TransitionRows>>> = const { std::cell::RefCell::new(None) };
}

/// Run `body`, a screen transition's actions, with `rows` the rule of the multi calls it makes itself; a service it
/// calls runs without it, so the multi calls of a service keep Java's order.
pub fn with_transition_rows<T>(rows: TransitionRows, body: impl FnOnce() -> T) -> T {
    let previous = TRANSITION_ROWS.with(|slot| slot.replace(Some(std::rc::Rc::new(rows))));
    let _restore = RowsAside(previous);
    body()
}

/// The transition's rule set aside for a service call, put back when it ends (or, from [`with_transition_rows`], the
/// rule before it).
struct RowsAside(Option<std::rc::Rc<TransitionRows>>);

impl RowsAside {
    fn take() -> Self {
        Self(TRANSITION_ROWS.with(|slot| slot.borrow_mut().take()))
    }
}

impl Drop for RowsAside {
    fn drop(&mut self) {
        let rows = self.0.take();
        TRANSITION_ROWS.with(|slot| *slot.borrow_mut() = rows);
    }
}

/// What [`prepare_async`] decided for an async call.
pub(super) enum AsyncCall {
    /// Queue the call with these parameters.
    Run(super::pool::CheckedCall),
    /// Queue nothing; a future gets this result at once.
    Skip(BTreeMap<String, Value>),
}

/// Java's `validateCall`, run as the caller before an async call is queued: an unknown or interface service is an error
/// at once, the parameters are converted and validated, the caller must be authorized for the service, and
/// `authUsername` is added. The worker checks the user and the authorizing grant again.
///
/// Nothing is queued when the parameters failed validation: the errors are in the message facade and a future gets an
/// empty result. Java queues the call anyway, without the authorization check, and its run fails the same validation.
/// In a sim session nothing is queued either, as Java's `ServiceCallAsyncImpl`, since a worker would not run in the
/// sim: a future gets `simSkipped` and `serviceName`.
pub(super) fn prepare_async(name: &str, parameters: &BTreeMap<String, Value>) -> Result<AsyncCall, Error> {
    let name = canonical(name);
    // Under the read fence a worker would run the call unfenced, so it is refused, not queued.
    crate::entity::fence::check_effect(crate::entity::fence::Effect::AsyncCall, &name)
        .map_err(|err| Error::new(err.message()))?;
    let facade = current_facade();
    if facade.as_ref().is_some_and(EntityFacade::sim_active) {
        tracing::info!("Skipping async service {name} in LLM sim session");
        let mut skipped = BTreeMap::new();
        skipped.insert("simSkipped".to_string(), Value::Bool(true));
        skipped.insert("serviceName".to_string(), Value::string(&name));
        return Ok(AsyncCall::Skip(skipped));
    }
    let def = resolve(&name, facade.as_ref())?;
    if def.kind == ServiceKind::Interface {
        return Err(Error::new(format!("Cannot run interface service [{}]", def.name)));
    }
    reject_queued_credentials(parameters)?;
    let installing = ExecutionContext::with_current(Caller::trusted_load).unwrap_or(false);
    let _checked = if !installing && crate::user::current_user_id()?.is_some() {
        ExecutionContext::with_current(ExecutionContext::require_authz)
    } else {
        None
    };
    let mut cleaned = match validate::clean(
        &def,
        std::borrow::Cow::Borrowed(parameters),
        facade.as_ref(),
        validate::called_from_outside(),
    ) {
        Ok(cleaned) => cleaned,
        Err(err) if err.kind() == crate::context::ErrorKind::Validation => {
            tracing::warn!(service = %def.name, "async call not queued, input failed validation: {}", err.message());
            return Ok(AsyncCall::Skip(BTreeMap::new()));
        }
        Err(err) => return Err(err),
    };
    // queued from a request, an entity-auto call goes without a stamp it was given, and is refused a custom field the user
    // may not change, as it would run here: the worker has no request to tell it so
    if def.kind == ServiceKind::EntityAuto && from_request() {
        if let Some(facade) = &facade {
            drop_posted_stamps(facade, &def.verb, &def.noun, &mut cleaned, 0);
            // and with its numbers read here: the worker's locale may be another
            if crate::web::sent_by_form() {
                facade.with_entity(&def.noun, |entity, _, _| {
                    for (name, value) in &mut cleaned {
                        if let Value::String(text) = &*value {
                            if let Some(number) = form_number(entity, name, text) {
                                *value = number;
                            }
                        }
                    }
                    Ok(())
                })?;
            }
            if !ExecutionContext::with_current(ExecutionContext::in_service_body).unwrap_or(false) {
                if let Some(refusal) = custom_field_refusal(facade, &def.verb, &def.noun, &cleaned) {
                    return Err(Error::new(refusal));
                }
            }
        }
    }
    reject_queued_credentials(&cleaned)?;
    let username = if installing {
        None
    } else {
        crate::user::current_username()?
    };
    cleaned.insert("authUsername".to_string(), username.map_or(Value::Null, Value::String));
    // The retry flag is not a declared parameter: it goes with the call to the worker's call, which takes it out.
    if let Some(retry) = parameters.get(crate::telemetry::operation::RETRY_PARAMETER) {
        cleaned.insert(crate::telemetry::operation::RETRY_PARAMETER.to_string(), retry.clone());
    }
    let caller = check_queued(&def, &cleaned, Tarpit::Count, |ctx| {
        Caller::capture(ctx, &def.name, &cleaned)
    })?;
    Ok(AsyncCall::Run(super::pool::CheckedCall {
        name,
        parameters: cleaned,
        caller,
        confirmed: false,
    }))
}

/// A submitted map cannot carry a second login, even for a service that skips parameter validation. Check
/// both forms before adding authUsername, which takes precedence over the nested form in a synchronous call.
fn reject_queued_credentials(parameters: &BTreeMap<String, Value>) -> Result<(), Error> {
    let password = parameters.get("authPassword");
    let nested = match parameters.get("authUserAccount") {
        Some(Value::Map(account)) => account.get("currentPassword"),
        _ => None,
    };
    if [password, nested].into_iter().flatten().any(|value| !is_empty(value)) {
        return Err(Error::new("Queued calls cannot switch user credentials"));
    }
    Ok(())
}

/// Temporarily push the exact service artifact. Untrack the check itself, even on a failed scope check.
fn check_queued<T>(
    def: &ServiceDef,
    parameters: &BTreeMap<String, Value>,
    tarpit: Tarpit,
    check: impl FnOnce(&ExecutionContext) -> Result<T, Error>,
) -> Result<T, Error> {
    ExecutionContext::with_current(|ctx| {
        ctx.push_checked(
            "AT_SERVICE",
            &def.name,
            auth_action(def),
            Authz::required_if(def.authenticate == Authenticate::Required),
            tarpit,
            Some(parameters),
        )?;
        ctx.untrack_hit();
        let result = check(ctx);
        ctx.pop()?;
        result
    })
    .ok_or_else(|| Error::new("no execution context for queued call"))?
}

/// A call an edge node delegates to its local node (plans/archive/Edge-Node.md §5.2), after the checks this node can make:
/// with the service's definition here, its authorization and `authenticate`, as an async call is checked before it is
/// queued; without one, a caller with no user is refused unless the conf entry allows anonymous callers. The local node
/// checks its own allowlist and `_EDGE_`'s grants again.
fn delegate_checked(
    name: &str,
    def: Option<&ServiceDef>,
    delegated: &crate::edge::delegate::Delegated,
    parameters: &BTreeMap<String, Value>,
) -> Result<BTreeMap<String, Value>, Error> {
    let entry = &delegated.entry;
    let authz_off = crate::context::ExecutionContext::with_current(|ctx| ctx.authz_disabled()).unwrap_or(true);
    let user = crate::user::current_username().ok().flatten();
    match def {
        Some(def) => {
            let checked = ExecutionContext::with_current(|ctx| {
                ctx.push_checked(
                    "AT_SERVICE",
                    &def.name,
                    verb_action(&def.verb),
                    Authz::required_if(def.authenticate == Authenticate::Required),
                    Tarpit::Count,
                    None,
                )?;
                ctx.untrack_hit();
                ctx.pop()
            });
            if let Some(Err(err)) = checked {
                return Err(err);
            }
            if def.authenticate == Authenticate::Required
                && !authz_off
                && user.is_none()
                && !crate::user::is_anonymous().unwrap_or(false)
            {
                return Err(Error::of_kind(
                    crate::context::ErrorKind::AuthenticationRequired,
                    format!("User must be logged in to call service {}", def.name),
                ));
            }
        }
        None if user.is_none() && !entry.allow_anonymous => {
            return Err(Error::of_kind(
                crate::context::ErrorKind::AuthenticationRequired,
                format!("User must be logged in to call service {name}, which this edge node delegates without its definition"),
            ));
        }
        None => {}
    }
    crate::edge::delegate::send(name, parameters, delegated)
}

/// [`sync`] with per-call overrides of authorization and the transaction attribute.
///
/// # Errors
///
/// Returns the errors of [`sync`].
pub fn sync_with(
    name: &str,
    parameters: &BTreeMap<String, Value>,
    options: &CallOptions,
) -> Result<BTreeMap<String, Value>, Error> {
    sync_input(
        name,
        std::borrow::Cow::Borrowed(parameters),
        options,
        Dispatch::Ordinary,
    )
}

/// [`sync_with`] of parameters the caller gives up: they are validated in place, not copied first.
///
/// # Errors
///
/// Returns the errors of [`sync`].
pub fn sync_with_owned(
    name: &str,
    parameters: BTreeMap<String, Value>,
    options: &CallOptions,
) -> Result<BTreeMap<String, Value>, Error> {
    sync_input(name, std::borrow::Cow::Owned(parameters), options, Dispatch::Ordinary)
}

/// [`sync_with_owned`] beside work that goes on whatever it answers (a job's word on how far it is): the errors the
/// service leaves in the message facade are the `Err`, and none of them stays there to fail the calls after it.
///
/// # Errors
///
/// Returns the errors of [`sync`], and those the service left as messages.
pub fn sync_apart(
    name: &str,
    parameters: BTreeMap<String, Value>,
    options: &CallOptions,
) -> Result<BTreeMap<String, Value>, Error> {
    let aside = ErrorsAside::push();
    let answer = sync_with_owned(name, parameters, options);
    let left = ExecutionContext::with_current(|ctx| {
        let mut messages = ctx.message();
        let left = messages.errors_string();
        messages.clear_errors();
        left
    })
    .unwrap_or_default();
    drop(aside);
    match answer {
        Ok(_) if !left.is_empty() => Err(Error::new(left)),
        other => other,
    }
}

enum Dispatch<'a> {
    Ordinary,
    /// A call that was queued, with the authority it carries: its parameters were checked when it was made.
    Queued(Option<&'a Proof>),
    Scope,
}

pub(super) fn queued_call(
    name: &str,
    parameters: &BTreeMap<String, Value>,
    options: &CallOptions,
    proof: Option<&Proof>,
) -> Result<BTreeMap<String, Value>, Error> {
    sync_input(
        name,
        std::borrow::Cow::Borrowed(parameters),
        options,
        Dispatch::Queued(proof),
    )
}

/// An optional application policy binds area and organization to deferred work. The input map is private
/// to this dispatcher. No ordinary caller can install its own scope by invoking the configured service.
pub(super) fn queued_scope(
    ctx: &ExecutionContext,
    service: &str,
    parameters: &BTreeMap<String, Value>,
    grant: Option<&str>,
    submitted: Option<&serde_json::Value>,
) -> Result<Option<serde_json::Value>, Error> {
    let Some(hook) = ctx
        .factory()
        .user_facade_attr("authz", "queued-context-service")
        .filter(|hook| !hook.trim().is_empty())
    else {
        return Ok(None);
    };
    let inputs = BTreeMap::from([
        ("serviceName".into(), Value::string(service)),
        (
            "parameters".into(),
            Value::Map(parameters.clone().into_iter().collect()),
        ),
        ("artifactAuthzId".into(), grant.map_or(Value::Null, Value::string)),
        (
            "submittedScope".into(),
            submitted.map_or(Value::Null, moqui_lib::json::from_json),
        ),
    ]);
    let options = CallOptions {
        disable_authz: true,
        no_remember_parameters: true,
        ignore_previous_error: true,
        throw_on_error: true,
        ..CallOptions::default()
    };
    if hook == service {
        return Err(Error::of_kind(
            crate::context::ErrorKind::Unauthorized,
            "Queued context service is internal",
        ));
    }
    let before = ctx.message().errors_added();
    let result = sync_input(&hook, std::borrow::Cow::Owned(inputs), &options, Dispatch::Scope)?;
    if ctx.message().errors_added() != before {
        return Err(Error::of_kind(
            crate::context::ErrorKind::Unauthorized,
            "Queued context service refused the scope",
        ));
    }
    match result.get("scope") {
        Some(scope @ Value::Map(_)) => Ok(Some(moqui_lib::json::to_json(scope))),
        _ => Err(Error::new(format!("Queued context service {hook} returned no scope"))),
    }
}

fn sync_input(
    name: &str,
    parameters: std::borrow::Cow<'_, BTreeMap<String, Value>>,
    options: &CallOptions,
    dispatch: Dispatch<'_>,
) -> Result<BTreeMap<String, Value>, Error> {
    // a thread whose run was ended (a job run that lost its lock or ran past its time, HL-026; a load run stopped) calls
    // no more services: its scripts end at their next step, and the Rust code it runs stops at its next call here
    if crate::script::run::interrupted() {
        return Err(Error::new(format!(
            "Service {name} not called: this thread's run was ended (its job lost its lock or ran past its time, or it was stopped)"
        )));
    }
    // a transition's row rule is for the multi calls it makes itself, not for those of the services it calls
    let command =
        !options.generic && ExecutionContext::with_current(ExecutionContext::in_service_body).unwrap_or(false);
    let _rows = RowsAside::take();
    // The call's authorization toggles end with it, on every exit: a body that throws between its disableAuthz() and
    // enableAuthz(), or never enables it again, leaves its caller as it was (a Java service would leave the flag set).
    // Made before the call's own disable guard, so it drops after it.
    let _kept = crate::context::ExecutionContext::with_current(crate::context::ExecutionContext::keep_authz);
    // a service's own code has the whole host, also when a preview's proposed text called it (SEC-AI-102)
    let _preview = crate::script::preview::lift();
    // A disabled outer frame does not delegate that bypass to nested services. This applies equally to
    // Rust, JS and XML calls, including transitions and entity rules. A trusted install and a worker
    // with no acting user still run as the system. A per-call opt-out lasts for that call only.
    let _checked = if !options.disable_authz
        && ExecutionContext::with_current(|ctx| {
            ctx.authz_disabled() && ctx.top_authz_info().is_some() && !Caller::trusted_load(ctx)
        })
        .unwrap_or(false)
        && crate::user::current_user_id()?.is_some()
    {
        ExecutionContext::with_current(ExecutionContext::require_authz)
    } else {
        None
    };
    let _authz = if options.disable_authz {
        crate::context::ExecutionContext::with_current(|ctx| ctx.disable_authz())
    } else {
        None
    };
    let name = canonical(name);
    let facade = current_facade();
    // On an edge node a service its conf delegates runs on the local node (plans/archive/Edge-Node.md §5.2); the edge node
    // may not have its definition. An all-in-one node delegates it only for a paired node's item (§10).
    let delegated = crate::edge::delegate::listed(&name);
    // An unknown service is an error first, as Java's `call` looks it up before `callSingle`.
    let (def, delegated) = match (resolve(&name, facade.as_ref()), delegated) {
        (Ok(def), delegated) => (Some(def), delegated),
        (Err(_), Some(delegated)) => (None, Some(delegated)),
        (Err(err), None) => return Err(err),
    };
    let label = def.as_ref().map_or(name.as_str(), |def| def.name.as_str());
    if matches!(dispatch, Dispatch::Scope) {
        if delegated.is_some() {
            return Err(Error::new("Queued context service must run locally"));
        }
    } else if ExecutionContext::with_current(|ctx| {
        ctx.factory()
            .user_facade_attr("authz", "queued-context-service")
            .filter(|hook| !hook.trim().is_empty())
    })
    .flatten()
    .is_some_and(|hook| hook == label)
    {
        return Err(Error::of_kind(
            crate::context::ErrorKind::Unauthorized,
            "Queued context service is internal",
        ));
    }
    // As Java's `callSingle`: with `ignorePreviousError` the errors so far are set aside until the call returns.
    let _set_aside = options.ignore_previous_error.then(ErrorsAside::push);
    if has_error() {
        tracing::warn!(service = %label, "Found error(s) before service {label}, so not running service");
        note_skipped_call();
        return Ok(BTreeMap::new());
    }
    // A transaction marked for rollback runs no more services, unless this one runs in a new transaction.
    if options.require_new_transaction != Some(true) {
        if let Some(tx) = facade.as_ref().and_then(|facade| facade.default_transactions().ok()) {
            if tx.is_rollback_only() {
                tracing::warn!(service = %label, "Transaction marked for rollback, not running service {label}");
                note_skipped_call();
                if !options.ignore_previous_error && !has_error() {
                    // With no error recorded, what marked it is not known to be a refusal (a deadline, a statement
                    // error a body caught, a fault taken back): a fault, so a client tries again (MD5-5).
                    let text = format!("Transaction marked for rollback, not running service {label}");
                    crate::context::ExecutionContext::with_current(|ctx| ctx.message().add_fault(text));
                }
                return Ok(BTreeMap::new());
            }
        }
    }
    if let Some(entry) = delegated {
        if matches!(dispatch, Dispatch::Queued(Some(_))) {
            return Err(Error::new(
                "Queued user authority cannot be transferred to another node",
            ));
        }
        return delegate_checked(&name, def.as_deref(), &entry, &parameters);
    }
    let Some(def) = def else {
        return Err(Error::new(format!("Service {name} not found")));
    };
    if def.internal && !command {
        return Err(Error::of_kind(
            crate::context::ErrorKind::Unauthorized,
            format!("Service {} is internal: only another service calls it", def.name),
        ));
    }
    let _profile = crate::telemetry::profile::operation(&def.name);
    super::coverage::record(&def.name);
    // Java's `currentParameters`: what a pre-validate rule sets is what is validated.
    // the credentials of the call as given, before a rule changes them (they log in after validation)
    let credentials = auth_credentials(&parameters);
    if let Dispatch::Queued(Some(proof)) = dispatch {
        reject_queued_credentials(&parameters)?;
        // A service's pre-validate and pre-auth rules can have effects. Check the original parameters before
        // those rules, then verify the actual frame again with any changes they made.
        check_queued(&def, &parameters, Tarpit::Skip, |_| proof.verify(&def.name))?;
    }
    let mut input = parameters;
    let mut operation_retry = options.operation_retry;
    if let Some(retry) = input.get(crate::telemetry::operation::RETRY_PARAMETER) {
        operation_retry |= moqui_lib::object::to_plain_string(retry) == "true";
        input.to_mut().remove(crate::telemetry::operation::RETRY_PARAMETER);
    }
    if super::seca::has_rules(&def.name, "pre-validate") {
        super::seca::run_seca_rules(&def.name, "pre-validate", input.to_mut(), None)?;
    }
    // Input that fails its checks is validation errors in the message facade and no run, as in Java: the caller sees
    // the errors (a screen shows them by their fields) instead of a failed call.
    let mark = crate::context::ExecutionContext::with_current(|ctx| ctx.message().error_mark());
    let outside = !matches!(dispatch, Dispatch::Queued(_)) && validate::called_from_outside();
    let mut cleaned = match validate::clean(&def, input, facade.as_ref(), outside) {
        Ok(cleaned) => cleaned,
        Err(err) if err.kind() == crate::context::ErrorKind::Validation && options.soft_validate => {
            if let Some(mark) = mark {
                crate::context::ExecutionContext::with_current(|ctx| {
                    let mut messages = ctx.message();
                    for text in messages.take_errors_since(mark) {
                        messages.add_message_typed(text, "danger");
                    }
                });
            }
            return Ok(BTreeMap::new());
        }
        Err(err) if err.kind() == crate::context::ErrorKind::Validation => {
            tracing::warn!(service = %def.name, "not run, input failed validation: {}", err.message());
            // not run, so no results: a guard whose input the request controls did not answer (MessageFacade::skipped_calls)
            note_skipped_call();
            return Ok(BTreeMap::new());
        }
        Err(err) => return Err(err),
    };
    // A call with credentials logs in first, as Java does with authUsername and authPassword, and the caller's user
    // is back when the call returns, as Java's logoutLocal in finally.
    let _login = match credentials {
        Some((username, password)) => match crate::user::login_user_local(&username, &password) {
            Ok(login) => Some(login),
            Err(err) => {
                add_error(err.message());
                return Ok(BTreeMap::new());
            }
        },
        None => None,
    };
    // Internal work with authorization disabled, a data load for one, needs no logged-in user.
    let authz_off = crate::context::ExecutionContext::with_current(|ctx| ctx.authz_disabled()).unwrap_or(true);
    if def.authenticate == Authenticate::Required
        && !authz_off
        && crate::user::current_username().ok().flatten().is_none()
        && !crate::user::is_anonymous().unwrap_or(false)
    {
        return Err(Error::of_kind(
            crate::context::ErrorKind::AuthenticationRequired,
            format!("User must be logged in to call service {}", def.name),
        ));
    }
    // As Java, an interface is an error before the run, not a failure of its body.
    if def.kind == ServiceKind::Interface {
        return Err(Error::new(format!(
            "Service {} is an interface and cannot be run",
            def.name
        )));
    }
    if def.service_type == "entity-implicit" {
        // As Java's `runImplicitEntityAuto`, which runs the pre-validate rules a second time and returns before the
        // pre-auth rules.
        super::seca::run_seca_rules(&def.name, "pre-validate", &mut cleaned, None)?;
    } else {
        // After the login and the authentication check, as Java's.
        super::seca::run_seca_rules(&def.name, "pre-auth", &mut cleaned, None)?;
    }
    // The service goes on the artifact stack, so the entity operations it makes inherit its
    // authorization. Only a service that requires authentication needs an allow record.
    let _frame = ServiceFrame::push(&def, &cleaned, options.no_remember_parameters)?;
    if let Dispatch::Queued(Some(proof)) = dispatch {
        proof.verify(&def.name)?;
    }
    let facade = facade.ok_or_else(|| Error::new("no entity facade is installed"))?;
    let guard = crate::service::semaphore::take(&def, &cleaned, &facade)?;
    let entity_name = if def.kind == ServiceKind::EntityAuto && !def.noun.is_empty() {
        def.noun.clone()
    } else {
        ServiceDef::semaphore_entity().to_string()
    };
    let tx = facade.transactions_for(&entity_name)?;
    let attribute = options.attribute(base_transaction(&def, options));
    // A call that begins its own transaction is a business operation: the frame's hooks tell its outcome.
    let mut operation = crate::telemetry::current().and_then(|telemetry| {
        let operation = telemetry.operation(&def.name, def.operation.as_deref(), def.operation_ref.as_deref())?;
        Some(OperationRun {
            telemetry,
            operation,
            started: std::time::Instant::now(),
            frame_before: tx.frame_token(),
            ended: None,
        })
    });
    // Java's `result`: empty until the runner returns, then its results, which the post-service rules may change.
    let mut produced: BTreeMap<String, Value> = BTreeMap::new();
    // Errors the service leaves in the message facade roll the transaction back but are not a
    // failure of the call: the results come back with the errors alongside, as in Java.
    let mut message_failed = false;
    // The body and its post-service rules ran; a failure after that is the commit's.
    let mut finished = false;
    let outcome = tx.run(attribute, options.timeout.or(def.timeout), || {
        // A service that begins no transaction is still bounded by a `transaction-timeout` it declares, on any thread
        // and for an async call too (plans/archive/High-Level-Review.md HL-035); a job adds its own limit around the call.
        let _deadline = crate::script::DeadlineGuard::new(tx.time_remaining().or(def.timeout));
        if let Some(run) = &mut operation {
            run.watch(&tx)?;
        }
        if def.no_tx_cache {
            crate::entity::cache::flush_and_disable(&facade, &tx)?;
        }
        super::seca::run_seca_rules(&def.name, "pre-service", &mut cleaned, None).map_err(script_err)?;
        if has_error() {
            tracing::warn!(service = %def.name, "errors before the service ran, so it was not run");
            note_skipped_call();
            return Ok(());
        }
        let call = AutoCall {
            generic: options.generic,
            on_behalf: options.on_behalf,
            command,
            trusted_load: false,
            from_request: from_request(),
        };
        let ran = execute(&def, &cleaned, &facade, call);
        // As Java's `finally` after the runner: tx-rollback rules are registered once the service ran, with its results,
        // empty when it failed. tx-commit is last so a post-service entity write can still register the feed schedule
        // hook.
        let registered = register_tx_rollback(&tx, &def.name, &cleaned, ran.as_ref().unwrap_or(&BTreeMap::new()));
        produced = ran?;
        registered?;
        // Java registers the tx-commit rules here too, with copies, so they do not see what the post-service rules set.
        let for_commit = super::seca::has_rules(&def.name, "tx-commit").then(|| (cleaned.clone(), produced.clone()));
        super::seca::run_seca_rules(&def.name, "post-service", &mut cleaned, Some(&mut produced))
            .map_err(script_err)?;
        finished = true;
        if has_error() {
            message_failed = true;
            // Under `ignore` with nothing in place there is no transaction to mark.
            if tx.in_transaction() {
                tx.set_rollback_only(format!("Error running service {} (message)", def.name))?;
            }
        } else if let Some((parameters, results)) = &for_commit {
            register_tx_commit(&tx, &def.name, parameters, results)?;
        }
        Ok(())
    });
    // As Java's `callSingle`, a failure of the body or of the commit is recorded in the message facade, the transaction
    // is rolled back, and the call returns the results as they were: empty when the runner failed. Only the framework's
    // authorization failure goes on as an error, as Java rethrows `ArtifactAuthorizationException`, and so does a failure
    // with no message facade to record it in.
    if let Some(run) = operation {
        run.finish(outcome.is_ok(), operation_retry, &cleaned);
    }
    let mut failure = match outcome {
        Ok(()) => None,
        // The rollback the message errors asked for.
        Err(_) if message_failed => None,
        Err(err) => Some(err),
    };
    if let Some(err) = &failure {
        // An authorization failure has already rolled back the transaction the call began, where Java's `finally`
        // commits what the body wrote before the refusal: safer, so a refused call leaves nothing (accepted, P6b-15).
        // Only the framework's own, which names the artifact it refused (across a script too): an application's
        // refusal of kind Unauthorized is recorded as any failure, so a caller's ignore-error holds (MD5-5).
        let authz = crate::context::Error::denied_of(err).is_some();
        if !authz {
            // Java tells the callbacks of a body failure; a commit failure comes after they heard the results.
            if finished {
                call_callbacks(&def.name, &cleaned, Ok(&produced));
            } else {
                call_callbacks(&def.name, &cleaned, Err(err));
            }
            if record_failure(&def.name, err, mark) && !options.throw_on_error {
                failure = None;
            }
        }
    } else {
        call_callbacks(&def.name, &cleaned, Ok(&produced));
    }
    // post-commit rules run whether or not the service worked. Those that skip on error do. As Java's, a failed call
    // gives them its results as they were, an empty map when the runner failed.
    let post = super::seca::run_seca_rules(&def.name, "post-commit", &mut cleaned, Some(&mut produced));
    drop(guard);
    if let Some(err) = failure {
        return Err(err.into());
    }
    post?;
    Ok(project(&def, produced))
}

/// The transaction a call of `def` begins, before the call's own options: the definition's, or, with the
/// `service-facade@tx-cache` property on, `cache` for a service whose definition and call say nothing of the transaction or
/// its cache (plans/archive/Profiling3.md S1, D3). A `cache` call that joins a transaction with no cache turns it to
/// holding for the rest of it, as Java's `initTransactionCache` does (`TransactionManager::run_bounded`, TX-Cache G9),
/// so with the setting on a default service does too; a read-through transaction stays read-through. Only a service of
/// XML actions or a script holds by default: a Rust or native service manages its own statements (the git server's
/// pushes, the artifact index), and an entity-auto one is a single statement. A call that asks for a new
/// transaction keeps the definition's too: that is how a body makes a row a racing caller may make first (ChatServices'
/// `ensure#UserStates` under `record#UserChange`), whose write must meet the race at its statement, not at a commit.
fn base_transaction(def: &ServiceDef, options: &CallOptions) -> TransactionAttribute {
    static DEFAULT_CACHE: std::sync::OnceLock<bool> = std::sync::OnceLock::new();
    let default_cache =
        *DEFAULT_CACHE.get_or_init(|| crate::context::conf_env::setting("service-facade@tx-cache") == "true");
    if default_cache
        && !def.transaction_declared
        && !def.no_tx_cache
        && options.use_transaction_cache.is_none()
        && options.require_new_transaction != Some(true)
        && matches!(def.kind, ServiceKind::Inline | ServiceKind::Script)
    {
        return TransactionAttribute::Cache;
    }
    def.transaction
}

/// A business operation in progress (plans/archive/Monitoring.md, Later: Business operations).
struct OperationRun {
    telemetry: Arc<crate::telemetry::Telemetry>,
    operation: Arc<crate::telemetry::operation::Operation>,
    started: std::time::Instant,
    /// The active transaction frame before the call, so a new one is the call's own.
    frame_before: Option<u64>,
    /// Set by the frame's hooks: 1 when it committed, 2 when it rolled back. None when the call joined a frame.
    ended: Option<Arc<std::sync::atomic::AtomicU8>>,
}

impl OperationRun {
    /// Inside the call's transaction: when the call began the frame, its commit and rollback hooks record the outcome.
    fn watch(&mut self, tx: &crate::transaction::TransactionManager) -> Result<(), Error> {
        let token = tx.frame_token();
        if token.is_none() || token == self.frame_before {
            return Ok(());
        }
        let ended = Arc::new(std::sync::atomic::AtomicU8::new(0));
        let committed = Arc::clone(&ended);
        tx.on_commit(move || committed.store(1, std::sync::atomic::Ordering::Relaxed))?;
        let rolled_back = Arc::clone(&ended);
        tx.on_rollback(move || rolled_back.store(2, std::sync::atomic::Ordering::Relaxed))?;
        self.ended = Some(ended);
        Ok(())
    }

    /// After the transaction ended: the run's metrics, and its name, outcome and reference on the service's span.
    fn finish(self, ok: bool, retries: bool, parameters: &BTreeMap<String, Value>) {
        let Some(ended) = self.ended else {
            return;
        };
        let committed = match ended.load(std::sync::atomic::Ordering::Relaxed) {
            1 => true,
            2 => false,
            // No hook ran, which a frame always does: go by the call's result.
            _ => ok,
        };
        let outcome = crate::telemetry::operation::Outcome::ended(committed, retries);
        self.telemetry.record_operation(
            &self.operation.name,
            outcome,
            Some(self.started.elapsed().as_secs_f64()),
        );
        crate::context::ExecutionContext::with_current(|ctx| {
            // the span's attributes are made only for a span that records them
            if !ctx.top_span_recording() {
                return;
            }
            let reference = self.operation.reference_of(parameters);
            ctx.set_top_span_attribute("moqui.operation.name", Value::string(&self.operation.name));
            ctx.set_top_span_attribute("moqui.operation.outcome", Value::string(outcome.as_str()));
            if let Some(reference) = reference {
                ctx.set_top_span_attribute("moqui.operation.ref", Value::String(reference));
            }
        });
    }
}

/// A call queued for a worker counts once as a `pending` run of its operation, when it is one: the worker's call will
/// own its transaction unless the service ignores transactions.
pub(crate) fn note_pending(name: &str) {
    let Some(telemetry) = crate::telemetry::current() else {
        return;
    };
    let Ok(def) = resolve(name, current_facade().as_ref()) else {
        return;
    };
    if matches!(
        def.transaction,
        TransactionAttribute::Ignore | TransactionAttribute::IgnoreSuspend
    ) {
        return;
    }
    if let Some(operation) = telemetry.operation(&def.name, def.operation.as_deref(), def.operation_ref.as_deref()) {
        telemetry.record_operation(&operation.name, crate::telemetry::operation::Outcome::Pending, None);
    }
}

/// Java's `catch (Throwable t)`: the failure's message and each cause's are added to the message facade, for the
/// client to show: the message text only ([`crate::context::client_text`]), without the script's stack, the generated
/// line or the Rust source location, which the server log has (the diagnostic, logged here). Display already writes the
/// causes after the message, so a cause is added on its own only when no error so far shows its text. False with no
/// execution context, where the error would be lost.
fn record_failure(service: &str, err: &LibError, since: Option<crate::context::ErrorMark>) -> bool {
    let missing_tool = err.to_string().contains("is not built into this host");
    // `throw new Error(ec.message.errorsString)` after refusals, marked with `errorMark()` or not: each is held already, and a
    // refusal is no failure
    let only_restates = || {
        let messages = ExecutionContext::with_current(|ctx| {
            ctx.message()
                .only_restates_since(since?, &crate::context::client_text(&err.to_string()))
                .then_some(())
        });
        let kind = crate::context::ErrorKind::of(err);
        (kind == crate::context::ErrorKind::General || crate::context::is_refusal_kind(kind))
            && messages.flatten().is_some()
    };
    if !missing_tool && only_restates() {
        tracing::info!(service, "Service {service} refused: {}", err.diagnostic());
        return true;
    }
    if missing_tool {
        // a tool this package leaves out (git, imap): its callers are told each time, the log once per service
        static TOLD: std::sync::OnceLock<std::sync::Mutex<std::collections::HashSet<String>>> =
            std::sync::OnceLock::new();
        let first = lock(TOLD.get_or_init(Default::default)).insert(service.to_string());
        if first {
            tracing::info!(service, "Service {service} is not available: {err}");
        }
    } else {
        tracing::error!(service, "Service {service} failed: {}", err.diagnostic());
    }
    // the whole text, its indented lines too, for telling a restatement of refusals; the client gets its client text
    let thrown = err.to_string();
    let mut texts = vec![crate::context::client_text(&thrown)];
    let mut source = std::error::Error::source(err);
    while let Some(cause) = source {
        let text = crate::context::client_text(&cause.to_string());
        if !text.is_empty() && !texts.iter().any(|known| known.contains(&text)) {
            texts.push(text);
        }
        source = cause.source();
    }
    // a tool this package leaves out is a refusal: asking again gets the same answer
    let kind = if missing_tool {
        crate::context::ErrorKind::BadRequest
    } else {
        crate::context::ErrorKind::of(err)
    };
    ExecutionContext::with_current(|ctx| {
        let mut messages = ctx.message();
        let kind = failure_kind(&messages, since, kind, &thrown);
        for text in texts {
            messages.add_failure(text, kind);
        }
    })
    .is_some()
}

/// The kind a failed body is recorded by, given the refusals it recorded since `since` (MD5-5). A rollback-only
/// transaction is a refusal only after refusals and no fault: otherwise a fault marked it without a word (a deadline, a
/// statement error the body caught, a fault taken back). A plain throw is a refusal only when it restates those
/// refusals (`throw new Error(ec.message.errorsString)`): each of them is a whole line of it
/// ([`crate::context::MessageFacade::restates_refusals_since`]). Any other throw is a fault, also after a refusal.
fn failure_kind(
    messages: &crate::context::MessageFacade,
    since: Option<crate::context::ErrorMark>,
    kind: crate::context::ErrorKind,
    text: &str,
) -> crate::context::ErrorKind {
    use crate::context::ErrorKind;
    // what the errors since the mark were, a sign-in or an authorization refusal kept as itself (MD5-5)
    let recorded = since.and_then(|mark| messages.kind_since(mark));
    match kind {
        // after refusals and no fault: theirs; else a fault marked it without a word
        ErrorKind::RollbackOnly => recorded.unwrap_or(ErrorKind::General),
        ErrorKind::General if since.is_some_and(|mark| messages.restates_refusals_since(mark, text)) => {
            recorded.unwrap_or(ErrorKind::Conflict)
        }
        other => other,
    }
}

/// The message errors set aside by `ignorePreviousError`, put back when dropped (Java's `pushErrors`/`popErrors`).
struct ErrorsAside;

impl ErrorsAside {
    fn push() -> Self {
        ExecutionContext::with_current(|ctx| ctx.message().push_errors());
        Self
    }
}

impl Drop for ErrorsAside {
    fn drop(&mut self) {
        ExecutionContext::with_current(|ctx| ctx.message().pop_errors());
    }
}

/// The artifact frame for a running service. It pops when dropped, and ends an anonymous login the
/// call started.
struct ServiceFrame {
    pushed: bool,
    anonymous: AnonymousLogin,
}

impl ServiceFrame {
    fn push(def: &ServiceDef, parameters: &BTreeMap<String, Value>, no_remember: bool) -> Result<Self, Error> {
        if !crate::user::context_entered() {
            return Ok(Self {
                pushed: false,
                anonymous: AnonymousLogin::default(),
            });
        }
        let authz = Authz::required_if(def.authenticate == Authenticate::Required);
        let outcome = crate::context::ExecutionContext::with_current(|ctx| {
            ctx.push_sync_service(&def.name, auth_action(def), authz, parameters)?;
            let remembered = (!def.no_remember_parameters && !no_remember).then_some(parameters);
            ctx.set_hit_detail(Some(&def.service_type), remembered);
            Ok(())
        });
        if let Some(Err(err)) = outcome {
            return Err(err);
        }
        let mut frame = Self {
            pushed: outcome.is_some(),
            anonymous: AnonymousLogin::default(),
        };
        // After the push, so the frame is the one marked. The grant is for the caller, when one is logged in: a call
        // below that logs in as someone else (authUsername) does not inherit it.
        let access = match def.authenticate {
            Authenticate::AnonymousAll => Some(AnonymousAccess::All),
            Authenticate::AnonymousView => Some(AnonymousAccess::View),
            _ => None,
        };
        if let Some(access) = access {
            let user_id = crate::user::current_user_id().ok().flatten();
            crate::context::ExecutionContext::with_current(|ctx| ctx.grant_anonymous(access, user_id.as_deref()));
            // Unlike a screen or REST path, the call goes on without the login: the grant already covers its artifacts.
            if let Err(err) = frame.anonymous.begin() {
                tracing::warn!(service = %def.name, error = %err, "the anonymous login of a service frame failed");
            }
        }
        Ok(frame)
    }
}

impl Drop for ServiceFrame {
    fn drop(&mut self) {
        // The login ends before the frame pops.
        self.anonymous.end();
        if self.pushed {
            crate::context::ExecutionContext::with_current(|ctx| {
                let _ = ctx.pop();
            });
        }
    }
}

/// `authUsername` and `authPassword`, or the same inside `authUserAccount`.
fn auth_credentials(parameters: &BTreeMap<String, Value>) -> Option<(String, String)> {
    let text = |value: Option<&Value>| value.map(moqui_lib::object::to_plain_string).unwrap_or_default();
    let (mut username, mut password) = (String::new(), String::new());
    if parameters.contains_key("authUsername") {
        username = text(parameters.get("authUsername"));
        password = text(parameters.get("authPassword"));
    } else if let Some(Value::Map(account)) = parameters.get("authUserAccount") {
        username = text(account.get("username"));
        if username.is_empty() {
            username = text(parameters.get("authUsername"));
        }
        password = text(account.get("currentPassword"));
        if password.is_empty() {
            password = text(parameters.get("authPassword"));
        }
    }
    (!username.is_empty() && !password.is_empty()).then_some((username, password))
}

/// A call skipped for a held error returns no results: the message facade counts it, so a screen does not show widgets
/// whose guard did not run (`MessageFacade::skipped_calls`).
fn note_skipped_call() {
    crate::context::ExecutionContext::with_current(|ctx| ctx.message().note_skipped_call());
}

fn add_error(message: &str) {
    let message = message.to_string();
    crate::context::ExecutionContext::with_current(|ctx| ctx.message().add_error(message));
}

fn register_tx_rollback(
    tx: &crate::transaction::TransactionManager,
    service: &str,
    parameters: &BTreeMap<String, Value>,
    results: &BTreeMap<String, Value>,
) -> Result<(), LibError> {
    register_tx_rules(tx, service, "tx-rollback", parameters, Some(results))
}

fn register_tx_commit(
    tx: &crate::transaction::TransactionManager,
    service: &str,
    parameters: &BTreeMap<String, Value>,
    results: &BTreeMap<String, Value>,
) -> Result<(), LibError> {
    register_tx_rules(tx, service, "tx-commit", parameters, Some(results))
}

/// Java's `SecaSynchronization`: when the transaction commits (or rolls back), the `tx-commit` (or `tx-rollback`)
/// rules run on a service worker, in a context and transaction of their own. A sim session never really commits, so
/// its rules do not run.
///
/// The worker restores the submitting actor and rechecks the original service frame before running the rules.
/// Unattended work registered under disabled authorization retains that system context.
///
/// A pattern rule runs here as at any other `when`. Java's `registerTx` compares the rule's service name, the pattern
/// text, to the called name, so its pattern tx rules never run (an accepted difference, P7a-15).
fn register_tx_rules(
    tx: &crate::transaction::TransactionManager,
    service: &str,
    when: &'static str,
    parameters: &BTreeMap<String, Value>,
    results: Option<&BTreeMap<String, Value>>,
) -> Result<(), LibError> {
    if !tx.in_transaction() || !super::seca::has_rules(service, when) {
        return Ok(());
    }
    let Some(factory) = ExecutionContext::with_current(|ctx| Arc::clone(ctx.factory())) else {
        return Ok(());
    };
    let sim = current_facade().is_some_and(|facade| facade.sim_active());
    // The rules would run on the service pool, outside the fence: a read that has them is refused.
    if !sim {
        crate::entity::fence::check_effect(
            crate::entity::fence::Effect::AsyncCall,
            &format!("the {when} rules of {service}"),
        )?;
    }
    let caller = ExecutionContext::with_current(|ctx| {
        // Even a service explicitly run with authorization off cannot enqueue its rules as an ungranted user.
        // An ordinary checked service already has its authorized frame on the stack.
        if (ctx.authz_disabled() || ctx.top_authz_info().is_some_and(|frame| frame.spec_fixture))
            && !Caller::trusted_load(ctx)
            && crate::user::current_user_id()?.is_some()
        {
            let _checked = ctx.require_authz();
            let def = resolve(service, current_facade().as_ref())?;
            check_queued(&def, parameters, Tarpit::Skip, |ctx| {
                Caller::capture(ctx, service, parameters)
            })
        } else {
            Caller::capture(ctx, service, parameters)
        }
    })
    .ok_or_else(|| LibError::from(Error::new("no execution context for transaction rules")))??;
    let rules = super::pool::TxRules {
        caller,
        service: service.to_string(),
        when: when.to_string(),
        parameters: parameters.clone(),
        results: results.cloned(),
        authz: ExecutionContext::with_current(ExecutionContext::registered_authz).unwrap_or_default(),
        only: None,
    };
    // Tx-commit rules are kept in the outbox, written in this transaction, so a crash before they run does not lose
    // them; their run deletes the row (HL-025). A sim session writes none.
    let outbox = match current_facade() {
        Some(facade) if when == "tx-commit" && !sim => {
            super::outbox::write(&facade, tx, &rules).map_err(LibError::from)?
        }
        _ => None,
    };
    let hook = move || {
        if sim {
            tracing::info!("Skipping {when} rules of {} in a sim session", rules.service);
            return;
        }
        // A full or stopping queue leaves the outbox row for the scheduler, or with none stores the run as a queued
        // job, instead of dropping it (HL-025).
        factory.service_pools().spawn_rules(&factory, rules, outbox);
    };
    if when == "tx-commit" {
        tx.on_commit(hook)
    } else {
        tx.on_rollback(hook)
    }
}

/// Run the `when` rules of `service` on the current context: the worker side of [`register_tx_rules`], from the service
/// queue, from the outbox or from a queued job. Each rule runs in a transaction of its own, inside the run's; a rule that
/// fails is logged and the others still run (`seca::run_tx_phase_rules`). With `outbox`, the row is deleted first in
/// the run's transaction, and a row another run took already runs nothing (HL-025); when rules failed, a row naming
/// only them is written in its place in that transaction, counting the attempt, so a later run tries them alone and the
/// rules that ran are not run again.
pub(crate) fn run_tx_rules(
    factory: &crate::context::ExecutionContextFactory,
    rules: &mut super::pool::TxRules,
    outbox: Option<&super::outbox::OutboxEntry>,
) -> Result<(), Error> {
    let facade = factory
        .entity()
        .ok_or_else(|| Error::new("no entity facade is installed"))?;
    let tx = facade.default_transactions()?;
    let kept = rules.clone();
    let super::pool::TxRules {
        service,
        when,
        parameters,
        results,
        authz,
        caller,
        only,
    } = rules;
    ExecutionContext::with_current(|ctx| {
        // The rules may change parameters. Keep the checked inputs for restoring the original scope.
        let inputs = parameters.clone();
        caller.with_authority(ctx, service, &inputs, |proof| {
            let _restored;
            let _checked;
            if let Some(proof) = proof {
                let def = resolve(service, Some(&facade))?;
                _checked = ServiceFrame::push(&def, parameters, true)?;
                proof.verify(&def.name)?;
            } else {
                let def = resolve(service, Some(&facade)).ok();
                let action = def.as_deref().map_or("all", auth_action);
                _restored = ctx.restore_authz(authz, "AT_SERVICE", service, action);
            }
            tx.run(TransactionAttribute::UseOrBegin, None, || {
                let mut attempts = None;
                if let Some(entry) = outbox {
                    match super::outbox::take(&facade, &entry.id).map_err(LibError::from)? {
                        Some(counted) => attempts = Some(counted + i64::from(!entry.claimed)),
                        None => {
                            tracing::info!(service = %service, when = %when, outbox = %entry.id, "the tx rules were run from the outbox already");
                            return Ok(());
                        }
                    }
                }
                let failed = super::seca::run_tx_phase_rules(service, when, parameters, results.as_mut(), only.as_deref(), |body| {
                    tx.run(TransactionAttribute::ForceNew, None, || body().map_err(Into::into))
                        .map_err(Into::into)
                });
                if let (Some(attempts), false) = (attempts, failed.is_empty()) {
                    super::outbox::write_failed(&facade, &tx, &kept, &failed, attempts).map_err(LibError::from)?;
                }
                Ok(())
            })
            .map_err(Into::into)
        })
    })
    .ok_or_else(|| Error::new("no execution context for transaction rules"))?
}

/// When a service registered by [`register_on_end`] runs, and where.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum OnEnd {
    /// On a service worker once the transaction commits (Java's `ServiceCallSpecial.registerOnCommit`).
    Commit,
    /// On a service worker once the transaction rolls back (`registerOnRollback`).
    Rollback,
    /// On this thread as soon as the transaction has committed, before the caller goes on: for work of the change's own
    /// whose outcome the caller's user is told of with it, and which must not undo the change
    /// ([`super::pool::run_here`]).
    CommitHere,
}

/// Java's `ServiceCallSpecial.registerOnCommit` and `registerOnRollback`: run `name` once the transaction in place
/// commits or rolls back, as `when` says.
///
/// The call is checked now, as an async call made here is ([`prepare_async`]): its input is validated and the caller
/// must be authorized for it, against the artifact stack in place, whose screen or service may authorize it by
/// inheritance. When the transaction ends those frames are gone (a screen transition commits after its screens are
/// popped), so the run rechecks the granting artifact and service as the user who registered the call. A call
/// refused here is an error and nothing is registered. A sim session registers nothing because it never commits.
///
/// # Errors
///
/// Returns an error for an unknown service, when no transaction is in place, or when the caller may not run the
/// service.
pub fn register_on_end(name: &str, parameters: &BTreeMap<String, Value>, when: OnEnd) -> Result<(), Error> {
    let name = canonical(name);
    let facade = current_facade().ok_or_else(|| Error::new("no entity facade is installed"))?;
    resolve(&name, Some(&facade))?;
    let tx = facade.default_transactions()?;
    if !tx.in_transaction() {
        return Err(Error::new(format!(
            "Cannot register service {name} to run at the end of a transaction: no transaction is in place"
        )));
    }
    let factory = super::pool::capture_factory()?;
    // a value leased from a vault stays in its operation: never a queued call's parameter (Vault-Instances §3.7)
    crate::vault_hooks::refuse_leased(&format!("call of {name} at the end of the transaction"), parameters)
        .map_err(Error::from)?;
    let call = match prepare_async(&name, parameters)? {
        AsyncCall::Run(call) => call,
        // A sim session, or input that failed validation, whose errors are in the message facade.
        AsyncCall::Skip(_) => return Ok(()),
    };
    let submit = move || {
        let name = call.name.clone();
        if when == OnEnd::CommitHere {
            super::pool::run_here(&factory, &call);
        } else if let Err(err) = factory.service_pools().submit_checked(&factory, call) {
            tracing::error!(error = %err, "Could not run service {name} registered for the end of the transaction");
        }
    };
    match when {
        OnEnd::Commit | OnEnd::CommitHere => tx.on_commit(submit)?,
        OnEnd::Rollback => tx.on_rollback(submit)?,
    }
    Ok(())
}

/// A call checked as its caller and not given to the service workers yet ([`hold_call`]). It does not keep its server.
pub struct HeldCall {
    factory: std::sync::Weak<crate::context::ExecutionContextFactory>,
    call: super::pool::CheckedCall,
    /// Of what held it, and not of what submits it.
    trace_context: Option<crate::telemetry::TraceContext>,
}

impl HeldCall {
    /// Run it on a service worker as the user it was held for, without waiting for it, as an async call. `told` hears once
    /// what became of it, on the thread where that is known: this one when it is not queued.
    ///
    /// # Errors
    ///
    /// Returns an error when its server is gone, or the call can neither be queued nor stored.
    pub fn submit(self, told: impl FnOnce(super::HeldEnd) + Send + 'static) -> Result<(), Error> {
        let told = super::pool::HeldBy::new(told);
        let gone = || Error::new(format!("the server of the call of {} is gone", self.call.name));
        let factory = self.factory.upgrade().ok_or_else(gone)?;
        let job = super::pool::CallJob::held(self.call, Arc::clone(&factory), self.trace_context, told);
        factory.service_pools().submit_job(job)
    }
}

/// An async call of `name` checked now, as [`async_call`] does, for its caller to give to the service workers later: work
/// that waits its turn on no thread. None where an async call would queue nothing (input that failed validation, a sim
/// session).
///
/// # Errors
///
/// Returns an error for an unknown service, or when the caller may not run it.
pub fn hold_call(name: &str, parameters: &BTreeMap<String, Value>) -> Result<Option<HeldCall>, Error> {
    let factory = super::pool::capture_factory()?;
    crate::vault_hooks::refuse_leased(&format!("call of {name} that waits"), parameters).map_err(Error::from)?;
    Ok(match prepare_async(name, parameters)? {
        AsyncCall::Run(call) => Some(HeldCall {
            factory: Arc::downgrade(&factory),
            call,
            trace_context: crate::telemetry::capture(),
        }),
        AsyncCall::Skip(_) => None,
    })
}

/// Java's `ServiceCallback`: told the in-parameters and the results of each call of a service, or its error.
pub trait ServiceCallback: Send + Sync {
    fn is_enabled(&self) -> bool {
        true
    }
    fn receive_result(&self, context: &BTreeMap<String, Value>, result: &BTreeMap<String, Value>);
    fn receive_error(&self, context: &BTreeMap<String, Value>, error: &LibError);
}

type Callbacks = std::sync::RwLock<std::collections::HashMap<String, Vec<Arc<dyn ServiceCallback>>>>;

fn callbacks() -> &'static Callbacks {
    static CALLBACKS: std::sync::OnceLock<Callbacks> = std::sync::OnceLock::new();
    CALLBACKS.get_or_init(Default::default)
}

/// Java's `ServiceFacade.registerCallback`: `callback` hears of every later call of `name`.
pub fn register_callback(name: &str, callback: Arc<dyn ServiceCallback>) {
    write(callbacks()).entry(canonical(name)).or_default().push(callback);
}

fn call_callbacks(name: &str, context: &BTreeMap<String, Value>, outcome: Result<&BTreeMap<String, Value>, &LibError>) {
    let list = read(callbacks()).get(name).cloned().unwrap_or_default();
    for callback in list.iter().filter(|callback| callback.is_enabled()) {
        match outcome {
            Ok(result) => callback.receive_result(context, result),
            Err(err) => callback.receive_error(context, err),
        }
    }
}

pub fn call(name: &str) -> Result<(), Error> {
    sync(name, &BTreeMap::new()).map(|_| ())
}

pub(crate) fn canonical(name: &str) -> String {
    if name.contains('#') {
        return name.to_string();
    }
    for verb in ["create", "update", "store", "delete"] {
        let prefix = format!("{verb}-");
        if let Some(rest) = name.strip_prefix(&prefix) {
            return format!("{verb}#{rest}");
        }
    }
    name.to_string()
}

/// The name of the service that a call of `name` runs, written the one way a definition has it: `update-Thing` and
/// `updateThing` of a defined one as `update#Thing`, and an entity by its short name or alias whole (`update#users` is
/// `update#moqui.security.UserAccount`). One that is not known is as it is named.
pub fn whole_name(name: &str) -> String {
    known_name(name).unwrap_or_else(|| dashed(&canonical(name)))
}

/// [`whole_name`] of `name` where it is a service that is defined or a write of an entity there is; `None` of any other text.
pub fn known_name(name: &str) -> Option<String> {
    let name = canonical(name);
    let defined = super::define::defined_name;
    if let Some(known) = defined(&name).or_else(|| defined(&dashed(&name))) {
        return Some(known);
    }
    let (verb, noun) = name.split_once('#').filter(|(verb, _)| !verb.contains('.'))?;
    let entity = crate::entity::info::entity_full_name(&current_facade()?, noun)?;
    Some(format!("{verb}#{entity}"))
}

/// `a.b.run-Thing` as `a.b.run#Thing`, as a data file has it.
fn dashed(name: &str) -> String {
    match name.rsplit_once('.') {
        Some((path, last)) if !name.contains('#') && last.contains('-') => {
            format!("{path}.{}", last.replacen('-', "#", 1))
        }
        _ => name.to_string(),
    }
}

/// The implicit entity-auto definitions made, by service name, kept with the facade whose entities they name. One
/// definition per name keeps its expanded parameters (see `validate::declared_in`) from one call to the next.
type ImplicitDefs = crate::entity::ByDefinition<Arc<ServiceDef>>;

pub(crate) fn resolve(name: &str, facade: Option<&EntityFacade>) -> Result<Arc<ServiceDef>, Error> {
    if let Some(def) = super::define::find(name) {
        return Ok(def);
    }
    let (verb, noun) = split_name(name);
    if matches!(verb.as_str(), "create" | "update" | "store" | "delete") && !noun.is_empty() {
        if let Some(facade) = facade {
            let generation = crate::entity::definition_generation(facade);
            if let Some(def) = facade.with_slot_read(ImplicitDefs::default, |defs| defs.get(name, generation)) {
                return Ok(def);
            }
            if facade.with_entity(&noun, |_, _, _| Ok(())).is_ok() {
                let def = Arc::new(ServiceDef::implicit(name, &verb, &noun));
                facade.with_slot(ImplicitDefs::default, |defs| {
                    defs.insert(name, generation, Arc::clone(&def))
                });
                return Ok(def);
            }
        }
    }
    Err(Error::new(format!("no service named {name}")))
}

fn split_name(name: &str) -> (String, String) {
    match name.split_once('#') {
        Some((verb, noun)) => (verb.to_string(), noun.to_string()),
        None => (name.to_string(), String::new()),
    }
}

/// The authorization action of the service `name`: its `authz-action`, else by its verb. A name with no definition goes
/// by the verb in the name, as Java's `TransitionItem.resolveAuthzAction`.
pub(crate) fn service_authz_action(name: &str) -> String {
    let name = canonical(name);
    if let Some(def) = super::define::find(&name) {
        return auth_action(&def).to_string();
    }
    let (verb, _) = split_name(&name);
    let verb = verb.rsplit('.').next().unwrap_or(&verb);
    verb_action(verb).to_string()
}

/// The `authenticate` of the service `name`. None when no service has that name, as for an implicit entity-auto one.
pub(crate) fn service_authenticate(name: &str) -> Option<super::define::Authenticate> {
    super::define::find(&canonical(name)).map(|def| def.authenticate)
}

/// The in-parameter names of a defined service, in definition order, with `auto-parameters` expanded. None when no
/// service has that name.
/// For a call whose in-map is the whole context (`parameters(ec.context)`): the declared in-parameters, when they are
/// all the call can use, so only they are read from the stack instead of every name the caller sees
/// (plans/archive/Profiling3.md W2). That holds when the service validates its input (`clean` keeps only the declared
/// names), has no pre-validate rule (which sees the input before), and is not entity-auto (which keeps a field's change
/// reason). None otherwise: the whole context then. The credentials and the operation retry flag a call reads are read
/// too.
pub(crate) fn context_in_params(name: &str) -> Option<Arc<[super::define::ParamDef]>> {
    let name = canonical(name);
    let facade = current_facade();
    if crate::edge::delegate::listed(&name).is_some() {
        return None;
    }
    let def = resolve(&name, facade.as_ref()).ok()?;
    if !def.validate_input || def.kind == ServiceKind::EntityAuto || super::seca::has_rules(&def.name, "pre-validate") {
        return None;
    }
    validate::declared_in(&def, facade.as_ref()).ok()
}

/// Which of `names` the service `name` declares as results and not as in-parameters, and did not give (`given`).
pub(crate) fn left_out(name: &str, names: &[String], given: impl Fn(&str) -> bool) -> Vec<String> {
    let Ok(def) = resolve(&canonical(name), current_facade().as_ref()) else {
        return Vec::new();
    };
    let declares =
        |params: &[super::define::ParamDef], name: &str| params.iter().any(|param| param.name.as_str() == name);
    let (takes, gives) = (
        super::define::merged_in_params(&def),
        super::define::merged_out_params(&def),
    );
    names
        .iter()
        .filter(|name| declares(&gives, name) && !declares(&takes, name) && !given(name))
        .cloned()
        .collect()
}

/// Whether a call of `name` with the whole context leaves out the maps in it: an entity-auto service that a screen calls
/// (a transition, or an action of one). Its call takes the context as it is, and what a screen's context holds came with
/// the request; a screen that writes nested records passes them in its in-map.
pub(crate) fn context_without_maps(name: &str) -> bool {
    if ExecutionContext::with_current(ExecutionContext::in_service_body).unwrap_or(false) {
        return false;
    }
    resolve(&canonical(name), current_facade().as_ref()).is_ok_and(|def| def.kind == ServiceKind::EntityAuto)
}

/// What a call reads from its input besides its declared in-parameters ([`context_in_params`]).
pub(crate) const CALL_INPUT_NAMES: [&str; 4] = [
    "authUsername",
    "authPassword",
    "authUserAccount",
    crate::telemetry::operation::RETRY_PARAMETER,
];

pub(crate) fn service_in_parameter_names(name: &str) -> Option<Vec<String>> {
    let form = service_form_info(name)?;
    Some(form.in_params.into_iter().map(|parameter| parameter.name).collect())
}

/// A defined service as a form builds fields from it (`auto-fields-service`, `auto-widget-service`): its noun, and its
/// parameters with `auto-parameters` expanded. None when no service has that name.
pub(crate) struct FormService {
    pub name: String,
    pub noun: String,
    pub in_params: Vec<super::define::ParamDef>,
    pub out_params: Vec<super::define::ParamDef>,
}

pub(crate) fn service_form_info(name: &str) -> Option<FormService> {
    let def = super::define::find(&canonical(name))?;
    let facade = crate::context::ExecutionContext::with_current(|ec| ec.factory().entity()).flatten();
    // merged by name: a name written after an auto-parameters is one field, not two
    let unexpanded = |err: Error, params: &[super::define::ParamDef]| {
        tracing::warn!(service = %def.name, error = %err, "auto-parameters not expanded for a form");
        super::validate::merged_declared(params)
    };
    let in_params = super::validate::declared_in(&def, facade.as_ref())
        .map_or_else(|err| unexpanded(err, &def.in_params), |params| params.to_vec());
    let out_params = super::validate::expand_params(&def, &def.out_params, facade.as_ref())
        .unwrap_or_else(|err| unexpanded(err, &def.out_params));
    Some(FormService {
        in_params,
        out_params,
        name: def.name.clone(),
        noun: def.noun.clone(),
    })
}

/// The entity of an implicit entity-auto service name such as `create#moqui.basic.Enumeration`, when it has no
/// definition of its own.
/// Java's `isServiceDefined`: a registered service, or an entity-auto name (`create`, `update`, `store`, `delete`)
/// of a defined entity. With no entity facade an entity-auto name counts as defined.
pub fn is_service_defined(name: &str, facade: Option<&EntityFacade>) -> bool {
    let name = canonical(name);
    if super::define::find(&name).is_some() {
        return true;
    }
    match (entity_auto_noun(&name), facade) {
        (Some(noun), Some(facade)) => crate::entity::info::is_entity_defined(facade, &noun),
        (Some(_), None) => true,
        (None, _) => false,
    }
}

pub(crate) fn entity_auto_noun(name: &str) -> Option<String> {
    let name = canonical(name);
    if super::define::find(&name).is_some() {
        return None;
    }
    let (verb, noun) = split_name(&name);
    (matches!(verb.as_str(), "create" | "update" | "store" | "delete") && !noun.is_empty()).then_some(noun)
}

/// A service as an agent's tool takes it (plans/archive/LLM-A2A-Assist.md 4.6): its definition (an implicit entity-auto one
/// too), its authorization action, its input checked and converted as a call checks it, and the JSON schemas of its
/// parameters and results as the OpenAPI document writes them.
pub struct ToolService {
    pub(crate) def: Arc<ServiceDef>,
}

impl ToolService {
    /// The service `name`, defined or entity-auto.
    ///
    /// # Errors
    ///
    /// Returns an error when no service has that name, or it is an interface or internal.
    pub fn of(name: &str) -> Result<Self, Error> {
        let def = resolve(&canonical(name), current_facade().as_ref())?;
        if def.kind == ServiceKind::Interface {
            return Err(Error::new(format!(
                "{} is an interface service, which cannot run",
                def.name
            )));
        }
        if def.internal {
            return Err(Error::new(format!(
                "{} is internal: only another service calls it",
                def.name
            )));
        }
        Ok(Self { def })
    }

    pub fn name(&self) -> &str {
        &self.def.name
    }

    /// view, create, update, delete or all: its `authz-action`, else by its verb.
    pub fn authz_action(&self) -> &str {
        auth_action(&self.def)
    }

    /// It is declared `read-only="true"`.
    pub fn read_only(&self) -> bool {
        self.def.read_only
    }

    /// Whether the user must be authorized for it (`authenticate` is not false or anonymous).
    pub fn needs_authz(&self) -> bool {
        self.def.authenticate == Authenticate::Required
    }

    /// The entity of an entity-auto service.
    pub fn entity_noun(&self) -> Option<String> {
        (self.def.kind == ServiceKind::EntityAuto && !self.def.noun.is_empty()).then(|| self.def.noun.clone())
    }

    pub fn verb(&self) -> &str {
        &self.def.verb
    }

    /// The input as a call checks it: converted, defaulted, unknown names dropped when the service validates its
    /// input. The validation errors the check adds to the message facade are taken out again. For an agent's tools,
    /// whose arguments come from outside a service even where the run is one.
    ///
    /// # Errors
    ///
    /// Returns the validation errors, each with its field.
    pub fn clean(&self, parameters: &BTreeMap<String, Value>) -> Result<BTreeMap<String, Value>, Error> {
        let mark = ExecutionContext::with_current(|ctx| ctx.message().error_mark());
        let cleaned = validate::clean(
            &self.def,
            std::borrow::Cow::Borrowed(parameters),
            current_facade().as_ref(),
            true,
        );
        if let Some(mark) = mark {
            ExecutionContext::with_current(|ctx| ctx.message().take_errors_since(mark));
        }
        cleaned
    }

    /// The names of its in-parameters, with `auto-parameters` expanded. None for an implicit entity-auto service.
    ///
    /// # Errors
    ///
    /// Returns an error when the `auto-parameters` cannot be expanded.
    pub(crate) fn parameter_names(&self, facade: Option<&EntityFacade>) -> Result<Vec<String>, Error> {
        Ok(validate::declared_in(&self.def, facade)?
            .iter()
            .filter(|param| !param.name.is_empty() && param.required != super::define::Required::Disabled)
            .map(|param| param.name.clone())
            .collect())
    }

    /// The same service without the in-parameters `names`, for the schema and the check of a call that does not give
    /// them.
    ///
    /// # Errors
    ///
    /// As [`Self::parameter_names`].
    pub(crate) fn without(
        &self,
        names: &std::collections::BTreeSet<String>,
        facade: Option<&EntityFacade>,
    ) -> Result<Self, Error> {
        let declared = validate::declared_in(&self.def, facade)?;
        let mut def = (*self.def).clone();
        def.in_params = declared
            .iter()
            .filter(|param| !names.contains(&param.name))
            .cloned()
            .collect();
        def.expanded_in = validate::ExpandedParams::default();
        Ok(Self { def: Arc::new(def) })
    }

    /// The JSON schema of the in-parameters.
    ///
    /// # Errors
    ///
    /// Returns an error when the `auto-parameters` cannot be expanded.
    pub fn input_schema(&self, facade: Option<&EntityFacade>) -> Result<Value, Error> {
        let params = validate::declared_in(&self.def, facade)?;
        // an implicit entity-auto service declares none: its entity's fields are its parameters
        if params.is_empty() && self.def.kind == ServiceKind::EntityAuto {
            if let Some(schema) =
                facade.and_then(|facade| super::rest::entity_auto_schema(facade, &self.def.verb, &self.def.noun))
            {
                return Ok(schema);
            }
        }
        let params: Vec<&super::define::ParamDef> = params
            .iter()
            .filter(|param| !param.name.is_empty() && param.required != super::define::Required::Disabled)
            .collect();
        Ok(super::rest::params_schema(
            &params,
            &mut super::rest::Schemas::new(facade),
        ))
    }

    /// The JSON schema of the out-parameters.
    pub fn output_schema(&self, facade: Option<&EntityFacade>) -> Value {
        let expanded = validate::expanded_out(&self.def);
        let params: Vec<&super::define::ParamDef> = expanded
            .iter()
            .filter(|param| !param.name.is_empty() && param.required != super::define::Required::Disabled)
            .collect();
        super::rest::params_schema(&params, &mut super::rest::Schemas::new(facade))
    }
}

fn auth_action(def: &ServiceDef) -> &str {
    def.authz_action.as_deref().unwrap_or_else(|| verb_action(&def.verb))
}

fn verb_action(verb: &str) -> &'static str {
    match verb {
        "create" => "create",
        "update" | "store" => "update",
        "delete" => "delete",
        // As Java's `ServiceDefinition.verbAuthzActionEnumMap`.
        "view" | "find" | "get" | "search" => "view",
        _ => "all",
    }
}

/// Run the service's body. `call` is for an entity-auto one.
fn execute(
    def: &ServiceDef,
    parameters: &BTreeMap<String, Value>,
    facade: &EntityFacade,
    call: AutoCall,
) -> Result<BTreeMap<String, Value>, LibError> {
    // what it does outside the database is refused whole, before a part of it is done
    if let Some(effect) = def.outside_effect {
        crate::entity::fence::check_effect(effect, &def.name)?;
    }
    // a component's own crate's too, which are of another kind
    if matches!(def.kind, ServiceKind::Rust | ServiceKind::Native) {
        crate::context::proposed::refuse_service(&def.name, &def.location)?;
    }
    // the page of a tab rests on what it reads
    let setup = def.sets_up().then(crate::entity::watch::read::begin_setup).flatten();
    let out = run_kind(def, parameters, facade, call)?;
    if let Some(setup) = setup {
        setup.end();
    }
    Ok(out)
}

fn run_kind(
    def: &ServiceDef,
    parameters: &BTreeMap<String, Value>,
    facade: &EntityFacade,
    call: AutoCall,
) -> Result<BTreeMap<String, Value>, LibError> {
    match def.kind {
        ServiceKind::Rust => match def.rust_fn {
            Some(run) => run(parameters, facade),
            None => Err(LibError::new(
                match super::rust_services::missing_feature(&def.location) {
                    Some(feature) => format!("service {}: {feature} is not built into this host", def.name),
                    None => format!("service {} has no rust function", def.name),
                },
            )),
        },
        ServiceKind::Native => {
            let run = def
                .native_fn
                .as_ref()
                .ok_or_else(|| LibError::new(format!("service {} has no native implementation", def.name)))?;
            ExecutionContext::with_current(|ec| {
                run.call(
                    ec,
                    &crate::native::ServiceInfo {
                        name: &def.name,
                        service_type: &def.service_type,
                        location: &def.location,
                        method: &def.method,
                    },
                    parameters,
                )
            })
            .ok_or_else(|| LibError::new("no execution context is entered"))?
        }
        ServiceKind::Interface => Err(LibError::new(format!("interface {} has no runner", def.name))),
        ServiceKind::Unsupported => Err(LibError::new(format!(
            "service {} runs {}, a script language this port does not run",
            def.name, def.location
        ))),
        ServiceKind::Script => run_script(def, parameters),
        ServiceKind::RemoteRest => {
            crate::entity::fence::check_effect(crate::entity::fence::Effect::RemoteCall, &def.name).and_then(|()| {
                super::remote::run_remote_rest(
                    &def.name,
                    &def.location,
                    // As Java: the service's `method` attribute, else the verb when it is an HTTP method, else POST.
                    Some(def.method.as_str()),
                    &def.verb,
                    parameters,
                    facade.sim_active(),
                )
                // the transport's reason (a certificate refused, a connection refused) stays as the source, for the log
                // (SEC-OUT-92)
                .map_err(|err| LibError::new(err.message()).with_source(err))
            })
        }
        ServiceKind::EntityAuto => run_entity(facade, &def.verb, &def.noun, parameters, 0, call),
        ServiceKind::Inline => run_inline(def, parameters),
    }
}

fn run_inline(def: &ServiceDef, parameters: &BTreeMap<String, Value>) -> Result<BTreeMap<String, Value>, LibError> {
    let _frame = crate::script::IsolatedContext::push();
    for (name, value) in parameters {
        crate::script::set_context_name(name, value.clone()).map_err(script_err)?;
    }
    if !def.actions.trim().is_empty() {
        def.actions_prepared
            .run(&def.actions, def.action_source.as_ref())
            .map_err(|err| in_service(def, err))?;
    }
    Ok(collect_outputs(def))
}

/// The declared out-parameters, read from the script frame.
/// The out-parameters a body left in its context, moved out of it: the context is popped next.
fn collect_outputs(def: &ServiceDef) -> BTreeMap<String, Value> {
    let mut out = BTreeMap::new();
    for param in super::validate::expanded_out(def).iter() {
        if param.name.is_empty() || param.required == super::define::Required::Disabled {
            continue;
        }
        if let Some(value) = crate::script::take_context_value(&param.name) {
            out.insert(param.name.clone(), value);
        }
    }
    out
}

/// A script service whose body is a JavaScript file. It reads the parameters as bare names and
/// leaves its results the same way, as inline actions do.
fn run_script(def: &ServiceDef, parameters: &BTreeMap<String, Value>) -> Result<BTreeMap<String, Value>, LibError> {
    let _frame = crate::script::IsolatedContext::push();
    for (name, value) in parameters {
        crate::script::set_context_name(name, value.clone()).map_err(script_err)?;
    }
    crate::script::run_script_location(&def.location).map_err(|err| in_service(def, err))?;
    Ok(collect_outputs(def))
}

/// A failure in a service's body, with the service named after it (Java logs "Error running service ..."): a script
/// error alone gives only a line in the generated code.
fn in_service(def: &ServiceDef, err: crate::context::Error) -> LibError {
    if err.message().contains("\n    in service ") {
        return err.into();
    }
    let message = format!("{}\n    in service {}", err.message().trim_end(), def.name);
    err.with_message(message).into()
}

fn script_err(err: crate::context::Error) -> LibError {
    err.into()
}

/// The results a caller gets: only the declared out-parameters, or all when none are declared. Java returns the
/// runner's map as it is; keeping to the declared ones means a body's other values do not reach a REST or remote
/// caller (accepted, P6b-14). Inline and script bodies have no `result` map to fill, as a script here may use that name.
fn project(def: &ServiceDef, values: BTreeMap<String, Value>) -> BTreeMap<String, Value> {
    let out_params = super::validate::expanded_out(def);
    let names: Vec<&str> = out_params
        .iter()
        .filter(|param| !param.name.is_empty() && param.required != super::define::Required::Disabled)
        .map(|param| param.name.as_str())
        .collect();
    if names.is_empty() {
        return values;
    }
    values
        .into_iter()
        .filter(|(name, _)| names.contains(&name.as_str()))
        .collect()
}

/// Why a generic write (Service REST's entity resources, a generic call's entity-auto service) may not write
/// `entity_name` with `parameters`, or None: the entities a generic write refuses (identity, audit, hosted-instance,
/// service-written and service job; a secret-config one but to a member of `ADMIN`), and a mail account's own server
/// (plans/archive/Security-Review-Medium.md SEC-TLS-85). Their own services, and the framework's own calls, still write them.
///
/// # Errors
///
/// Returns an error when the entity or the account's server cannot be read.
pub fn generic_entity_refusal(
    facade: &EntityFacade,
    entity_name: &str,
    parameters: &BTreeMap<String, Value>,
) -> Result<Option<String>, Error> {
    use crate::entity::sensitive;
    let full_name = facade
        .with_entity(entity_name, |entity, _, _| Ok(entity.full_name.clone()))
        .unwrap_or_else(|_| entity_name.to_string());
    let refused = sensitive::is_write_refused(facade, entity_name)
        && !(sensitive::is_secret_config_entity(&full_name) && crate::user::is_in_group("ADMIN")?);
    if refused || sensitive::account_owned_email_server(facade, &full_name, parameters)? {
        return Ok(Some(format!(
            "Entity {full_name} is written only by its own services, not by a generic call of its entity-auto services nor as a record nested in another"
        )));
    }
    Ok(None)
}

/// Why a generic call's entity-auto write of a `UserAccount` may not go, or None: it sets or clears a password field (a
/// blank one of a new account, as a form of every field sends it, clears nothing), or changes
/// an identity field (`username`, `emailAddress`, `disabled` and the rest) of an account that is there, as the
/// generic tools' `protectUserAccounts` refuses; a new account may be created with its identity fields. Identity and
/// password changes go through the account services and screens, which check who may change whom
/// (plans/archive/Security-Review-Medium.md SEC-TLS-85).
///
/// # Errors
///
/// Returns an error when the stored account cannot be read.
pub fn account_write_refusal(
    facade: &EntityFacade,
    verb: &str,
    entity_name: &str,
    parameters: &BTreeMap<String, Value>,
) -> Result<Option<String>, LibError> {
    use crate::entity::sensitive;
    let full_name = facade
        .with_entity(entity_name, |entity, _, _| Ok(entity.full_name.clone()))
        .unwrap_or_else(|_| entity_name.to_string());
    if verb == "delete" || !sensitive::is_user_account_entity(&full_name) {
        return Ok(None);
    }
    let given = |field: &str| {
        parameters
            .get(field)
            .is_some_and(|value| verb != "create" || !is_empty(value))
    };
    if let Some(field) = sensitive::USER_ACCOUNT_SECRET_FIELDS.iter().find(|field| given(field)) {
        return Ok(Some(format!(
            "The {field} of {full_name} is not taken by a generic call of its entity-auto services"
        )));
    }
    let named: Vec<&str> = sensitive::USER_ACCOUNT_IDENTITY_FIELDS
        .iter()
        .copied()
        .filter(|field| parameters.contains_key(*field))
        .collect();
    let user_id = parameters
        .get("userId")
        .map(moqui_lib::object::to_plain_string)
        .unwrap_or_default();
    if named.is_empty() || user_id.is_empty() {
        return Ok(None);
    }
    let stored = {
        let _authz = ExecutionContext::with_current(ExecutionContext::disable_authz);
        facade
            .find(&full_name)?
            .eq("userId", Value::string(&user_id))
            .use_cache(false)
            .one()?
    };
    let Some(stored) = stored else {
        return Ok(None);
    };
    Ok(named
        .into_iter()
        .find(|field| !sensitive::same_account_value(parameters.get(*field), stored.get(field)))
        .map(|field| {
            format!(
                "The {field} of an existing {full_name} is changed through the account services, not by a generic call"
            )
        }))
}

/// How an entity-auto write was called, for it and the records nested in it.
#[derive(Clone, Copy, Default)]
struct AutoCall {
    /// The data loader's and the ETL loader's write ([`store_entity`]): it can supply historical creation fields, and a
    /// record of an optimistic-lock entity that names no version is written over the current row. Never through a
    /// service.
    trusted_load: bool,
    /// A non-generic call made inside the body of a service.
    command: bool,
    /// A generic call ([`CallOptions::generic`]): the record is refused where a generic write is refused. The
    /// framework's own calls (a service's or screen's `service-call`, [`store_entity`]) are not; a record nested in
    /// one is, whoever calls ([`run_entity`]).
    generic: bool,
    /// [`CallOptions::on_behalf`].
    on_behalf: bool,
    /// An entity-auto call made from a request ([`from_request`]): a `lastUpdatedStamp` it was given is not written
    /// ([`posted_stamp_kept`]).
    from_request: bool,
}

impl AutoCall {
    /// Whether what is written is whatever someone outside gave: a generic call, one made for another, or one a request
    /// makes with no service between them. A service's own body decided what it writes, and a load is trusted.
    fn direct(self) -> bool {
        self.generic || self.on_behalf || (self.from_request && !self.command && !self.trusted_load)
    }
}

/// Why an entity-auto `verb` of `noun` with `parameters` is refused to the current user for its custom fields, or None: it
/// sets one they may not change, in the record or one nested in it, or picks the records to delete by one they do not see
/// (docs/data/Custom-Fields.md). For a call whose parameters are not its caller's own.
#[must_use]
pub fn custom_field_refusal(
    facade: &EntityFacade,
    verb: &str,
    noun: &str,
    parameters: &BTreeMap<String, Value>,
) -> Option<String> {
    nested_field_refusal(facade, verb, noun, parameters, 0)
}

fn nested_field_refusal(
    facade: &EntityFacade,
    verb: &str,
    noun: &str,
    parameters: &BTreeMap<String, Value>,
    depth: u32,
) -> Option<String> {
    if depth > 8 {
        return None;
    }
    if let Some(refusal) = field_refusal(facade, verb, noun, parameters) {
        return Some(refusal);
    }
    if verb == "delete" {
        return None;
    }
    parameters
        .iter()
        .filter(|(key, value)| !reserved(key) && matches!(value, Value::Map(_) | Value::List(_)))
        .find_map(|(key, value)| {
            // the links that a call writes through ([`nest`]), which is never a load
            let link = link_for(facade, noun, key, false).ok().flatten()?;
            nested_maps(value)
                .iter()
                .find_map(|child| nested_field_refusal(facade, "store", &link.entity, child, depth + 1))
        })
}

/// [`custom_field_refusal`] of one record.
fn field_refusal(
    facade: &EntityFacade,
    verb: &str,
    noun: &str,
    parameters: &BTreeMap<String, Value>,
) -> Option<String> {
    use crate::entity::custom_fields;
    if verb == "delete" {
        custom_fields::condition_refusal(facade, noun, parameters.keys().map(String::as_str))
    } else {
        custom_fields::write_refusal(facade, noun, parameters)
    }
}

/// Whether the current call comes from outside: a web request runs, or a screen render does (a transition or an action
/// of one, an agent's canvas write, which renders with no HTTP request), the services it calls included. An entity-auto
/// write made here takes no `lastUpdatedStamp` it was given ([`posted_stamp_kept`]); an async call queued here is queued
/// without one ([`prepare_async`]).
pub(crate) fn from_request() -> bool {
    crate::web::current_request().is_some() || crate::screen::active_depth() > 0
}

/// Whether a `lastUpdatedStamp` given to an entity-auto `verb` of `noun` from a request is kept: only for an update of
/// an entity with optimistic locking, or a store of such an entity's existing row, where it is the version the caller
/// read, checked and never written. Elsewhere the write takes the transaction's stamp, so a request cannot backdate a
/// row (a deliberate difference from Java's `setFields`, plans/Parity-Diffs.md).
pub(crate) fn posted_stamp_kept(
    facade: &EntityFacade,
    verb: &str,
    noun: &str,
    parameters: &BTreeMap<String, Value>,
) -> bool {
    // nothing to keep, so no row to look for
    if !parameters.contains_key("lastUpdatedStamp") {
        return false;
    }
    let optimistic = facade
        .with_entity(noun, |entity, _, _| Ok(entity.optimistic_lock))
        .unwrap_or(false);
    match verb {
        "update" => optimistic,
        "store" => optimistic && row_exists(facade, noun, parameters),
        _ => false,
    }
}

/// Whether the row of `noun` that `parameters` name by their primary key is there; false when a key field is missing.
fn row_exists(facade: &EntityFacade, noun: &str, parameters: &BTreeMap<String, Value>) -> bool {
    let found = || -> Result<bool, LibError> {
        let mut find = facade.find(noun)?;
        for name in crate::entity::cache::pk_field_names(facade, noun)?.iter() {
            match parameters
                .get(name)
                .filter(|value| !value.is_null() && !is_empty(value))
            {
                Some(value) => find = find.eq(name, value.clone()),
                None => return Ok(false),
            }
        }
        Ok(find.use_cache(false).count()? > 0)
    };
    found().unwrap_or(false)
}

/// The number a form's `text` is for the field `name` of `entity`, read by the user's locale: `65.000` is 65000 in German.
/// None for a field of another type, and for text that is not a number.
fn form_number(entity: &moqui_db::model::EntityDefinition, name: &str, text: &str) -> Option<Value> {
    moqui_entity::hooks::typed_number(text, &entity.field(name)?.java_type)
}

/// Take a `lastUpdatedStamp` out of the parameters of an entity-auto call made from a request, and out of the records
/// nested in them (each stored, as [`nest`] runs it), unless [`posted_stamp_kept`] keeps it: as the call would if it
/// ran here. A nested record's key takes what [`fill_link`] gives it from its parent's parameters. As [`run_entity`],
/// no deeper than 8 levels: a call nested deeper is refused when it runs.
fn drop_posted_stamps(
    facade: &EntityFacade,
    verb: &str,
    noun: &str,
    parameters: &mut BTreeMap<String, Value>,
    depth: u32,
) {
    if depth > 8 {
        return;
    }
    if !posted_stamp_kept(facade, verb, noun, parameters) {
        parameters.remove("lastUpdatedStamp");
    }
    let parent = parameters.clone();
    for (key, value) in parameters.iter_mut() {
        if reserved(key) {
            continue;
        }
        let Ok(Some(link)) = link_for(facade, noun, key, false) else {
            continue;
        };
        let children: Vec<&mut Value> = if matches!(value, Value::Map(_)) {
            vec![value]
        } else if let Value::List(items) = value {
            items.iter_mut().filter(|item| matches!(item, Value::Map(_))).collect()
        } else {
            continue;
        };
        for child in children {
            let Value::Map(entries) = child else {
                continue;
            };
            let mut record = copy_map(entries.iter());
            fill_link(&mut record, &parent, None, &link);
            let had_stamp = record.contains_key("lastUpdatedStamp");
            drop_posted_stamps(facade, "store", &link.entity, &mut record, depth + 1);
            if had_stamp && !record.contains_key("lastUpdatedStamp") {
                entries.shift_remove("lastUpdatedStamp");
            }
            // the records nested in it, as dropped there
            for (name, nested) in entries.iter_mut() {
                if let Some(dropped) = record.remove(name.as_str()) {
                    if matches!(nested, Value::Map(_) | Value::List(_)) {
                        *nested = dropped;
                    }
                }
            }
        }
    }
}

/// An entity-auto write of `noun` and the records nested in it. A nested record is one of a relationship the entity
/// declares and that may be written through it ([`link_for`]), and but in a load never of an entity only its own services
/// write: a service that writes one of those calls it for that entity.
fn run_entity(
    facade: &EntityFacade,
    verb: &str,
    noun: &str,
    parameters: &BTreeMap<String, Value>,
    depth: u32,
    call: AutoCall,
) -> Result<BTreeMap<String, Value>, LibError> {
    if depth > 8 {
        return Err(LibError::new("nested entity-auto is too deep"));
    }
    if call.generic || (depth > 0 && !call.trusted_load) {
        let refusal = match generic_entity_refusal(facade, noun, parameters) {
            Ok(None) => account_write_refusal(facade, verb, noun, parameters)?,
            Ok(refusal) => refusal,
            Err(err) => return Err(LibError::new(err.message())),
        };
        if let Some(refusal) = refusal {
            tracing::warn!(entity = %noun, nested = depth > 0, "{refusal}");
            return Err(LibError::new(refusal));
        }
    }
    if call.direct() {
        if let Some(refusal) = field_refusal(facade, verb, noun, parameters) {
            return Err(LibError::new(refusal));
        }
    }
    // the entities only their own services write (the database audit, SQL run tokens, external connections, ETL
    // mappings and runs): never through an entity-auto service, whoever calls it
    if crate::entity::sensitive::is_audit_entity(noun) {
        return Err(LibError::new(format!(
            "Entity {noun} is written only by its own services, not by {verb}#{noun}"
        )));
    }
    // As Java's `setFields`, only the entity's fields are set: an implicit call passes its parameters as they came, but
    // for a `lastUpdatedStamp` given to it from a request, which is not written ([`posted_stamp_kept`]). A nested record
    // is stored, so its given stamp is kept only for an optimistic-lock entity's existing row.
    let drop_stamp = call.from_request && !posted_stamp_kept(facade, verb, noun, parameters);
    let settable = |entity: &moqui_db::model::EntityDefinition, key: &str, value: &Value| {
        !reserved(key)
            && entity.field(key).is_some_and(|f| {
                (call.trusted_load || !f.is_creation_stamp())
                    && (f.is_json() || !matches!(value, Value::Map(_) | Value::List(_)))
            })
            && !(drop_stamp && key == "lastUpdatedStamp")
    };
    let pk_names = crate::entity::cache::pk_field_names(facade, noun)?;
    let pk_names: &[String] = &pk_names;
    if verb == "delete" {
        delete_entity(facade, noun, parameters, pk_names)?;
        return Ok(BTreeMap::new());
    }
    // The audit row of a field reads `{field}_changeReason` from the context (`field_rw::insert_audit`, as Java), so the
    // reasons passed to the service are in a frame of their own while the record is written (Commerce F63).
    let reasons: moqui_lib::object::ValueMap = parameters
        .iter()
        .filter(|(key, value)| key.ends_with(super::validate::CHANGE_REASON) && !is_empty(value))
        .map(|(key, value)| (key.clone(), value.clone()))
        .collect();
    let reasons = (!reasons.is_empty()).then(|| crate::script::ContextFrame::push_entries(reasons));
    // A blank form field posts "": as Java's `setFields` with setIfEmpty (`EntityJavaUtil.setFieldsEv`), an empty text is
    // null for every field (a drop-down left empty clears a foreign key, which "" would fail). A form's number text is
    // read by the user's locale, as a typed service parameter's is ([`form_number`]).
    let by_form = !call.trusted_load && crate::web::sent_by_form();
    let fields = facade.with_entity(noun, |entity, _, _| {
        Ok(parameters
            .iter()
            .filter(|(key, value)| settable(entity, key, value))
            .map(|(key, value)| match value {
                Value::String(text) if text.is_empty() => (key, Value::Null),
                Value::String(text) if by_form => {
                    (key, form_number(entity, key, text).unwrap_or_else(|| value.clone()))
                }
                _ => (key, value.clone()),
            })
            .collect::<Vec<_>>())
    })?;
    let mut record = facade.make_value(noun)?;
    for (key, value) in fields {
        record.set(key, value);
    }
    // `EntityAutoServiceRunner.checkFromDate`: a `fromDate` primary key left out of a create or store is
    // `ec.user.nowTimestamp`. Grant periods now have their own id. Preserve the implicit start
    // on a new grant, never on an edit of an existing period.
    let new_grant = matches!(
        record.entity_name(),
        "moqui.security.UserGroupMember" | "moqui.security.UserGroupPermission"
    ) && (verb == "create" || pk_missing(&record, pk_names));
    if matches!(verb, "create" | "store")
        && (new_grant || pk_names.iter().any(|name| name == "fromDate"))
        && record
            .get("fromDate")
            .is_none_or(|value| value.is_null() || is_empty(value))
    {
        record.set("fromDate", crate::user::now_effective_value());
    }
    // a primary key field with a default (a content date, say) takes it before a missing key is sequenced
    if matches!(verb, "create" | "store") && pk_missing(&record, pk_names) {
        let with_defaults = facade.apply_field_defaults(noun, record.fields())?;
        for name in pk_names {
            let missing = record.get(name).is_none_or(|value| value.is_null() || is_empty(value));
            if let Some(value) = with_defaults
                .get(name.as_str())
                .filter(|value| missing && !value.is_null())
            {
                record.set(name, value.clone());
            }
        }
    }
    // A service may issue a command on the current row (post a payment, advance an invoice).
    // It takes a write lock before deciding the transition and carries that version to the SQL predicate.
    // Never infer a version for a direct edit or a nested input record, or replace a supplied version. A data load or
    // an ETL run writes what its source says over the row, as its upsert does: a record that names no version takes the
    // current one, so loading the same data twice stores it twice.
    if (call.command || call.trusted_load)
        && (depth == 0 || call.trusted_load)
        && matches!(verb, "update" | "store")
        && !parameters.contains_key("lastUpdatedStamp")
        && !pk_missing(&record, pk_names)
        && facade.with_entity(noun, |entity, _, _| Ok(entity.optimistic_lock))?
        && (call.trusted_load || facade.transactions_for(noun)?.in_transaction())
    {
        let in_transaction = facade.transactions_for(noun)?.in_transaction();
        let mut current = facade.find(noun)?.use_cache(false).for_update(in_transaction);
        for name in pk_names {
            current = current.eq(name, record.get(name).cloned().unwrap_or(Value::Null));
        }
        if let Some(row) = current.one()? {
            record.set(
                "lastUpdatedStamp",
                row.get("lastUpdatedStamp").cloned().unwrap_or(Value::Null),
            );
        }
    }
    let mut status_out = BTreeMap::new();
    let posted = call.from_request && !call.trusted_load;
    match verb {
        "update" => {
            // A row the user does not find has no status to check the new one against. The finds of the entity and the
            // update may be authorized by different records, so the update alone need not refuse it; the answer is the
            // same whether the row is not there or is hidden from the user.
            if check_status(facade, noun, &record, pk_names, parameters, &mut status_out, posted)? == Some(false) {
                return Err(LibError::new(facade.missing_update(noun, record.fields())));
            }
            record.update(facade)?
        }
        "create" => {
            assign_sequence(facade, &mut record, pk_names)?;
            record.create(facade)?;
        }
        "store" => {
            if pk_missing(&record, pk_names) {
                assign_sequence(facade, &mut record, pk_names)?;
                record.create(facade)?;
            } else if parameters.contains_key("statusId")
                && facade.with_entity(noun, |entity, _, _| Ok(entity.has_field("statusId")))?
            {
                // Java's store checks status with one uncached read. A missing row is created
                // directly; other stores choose create/update through EntityValue.refresh.
                if check_status(facade, noun, &record, pk_names, parameters, &mut status_out, posted)? == Some(true) {
                    record.create_or_update(facade)?;
                } else {
                    record.create(facade)?;
                }
            } else {
                record.create_or_update(facade)?;
            }
        }
        other => return Err(LibError::new(format!("entity-auto verb {other} is not supported"))),
    }
    // a nested record takes the reasons passed with it, not its parent's
    drop(reasons);
    nest(facade, verb, noun, parameters, &record, depth, call)?;
    let mut out = status_out;
    for pk in pk_names {
        if let Some(value) = record.get(pk) {
            out.insert(pk.clone(), value.clone());
        }
    }
    Ok(out)
}

/// `EntityAutoServiceRunner.deleteEntity`: every primary key field is needed, and `*` in one or more of them deletes
/// each record that matches the other fields, and keys of a json field, given; it is refused when names the entity does
/// not have are all that is given beside the `*`, as a mistyped name would take every record. Java deletes only the named
/// records, not nested ones: deleting children after the parent would break their foreign keys, and before it would
/// delete rows the caller never named.
fn delete_entity(
    facade: &EntityFacade,
    noun: &str,
    parameters: &BTreeMap<String, Value>,
    pk_names: &[String],
) -> Result<(), LibError> {
    let given = |name: &String| {
        parameters
            .get(name)
            .is_some_and(|value| !value.is_null() && !is_empty(value))
    };
    if pk_names.is_empty() || !pk_names.iter().all(given) {
        return Err(LibError::new(
            "Must specify all primary key fields to delete, can use wildcard of '*' in one or more PK fields to delete multiple records",
        ));
    }
    let wildcard = |name: &str| parameters.get(name).and_then(Value::as_str) == Some("*");
    if pk_names.iter().any(|name| wildcard(name)) {
        let fields = facade.with_entity(noun, |entity, _, _| {
            let mut fields: Vec<String> = entity.fields.iter().map(|field| field.name.clone()).collect();
            // `customFields.severity`: one that is no key is an error of the find
            let key = |name: &&String| JsonKey::split(name).is_some_and(|(field, _)| entity.is_json_field(field));
            fields.extend(parameters.keys().filter(key).cloned());
            Ok(fields)
        })?;
        let mut find = facade.find(noun)?;
        let mut narrowed = false;
        for field in &fields {
            if wildcard(field) {
                continue;
            }
            if let Some(value) = parameters.get(field).filter(|value| !is_empty(value)) {
                find = find.eq(field, value.clone());
                narrowed = true;
            }
        }
        let unknown: Vec<&str> = parameters
            .iter()
            .filter(|(name, value)| !is_empty(value) && !reserved(name) && !fields.contains(name))
            .map(|(name, _)| name.as_str())
            .collect();
        if !narrowed && !unknown.is_empty() {
            return Err(LibError::new(format!(
                "{noun} does not have {}: nothing given narrows which records to delete",
                unknown.join(", ")
            )));
        }
        for row in find.list()?.iter() {
            row.delete(facade)?;
        }
        return Ok(());
    }
    let mut record = facade.make_value(noun)?;
    for name in pk_names {
        if let Some(value) = parameters.get(name) {
            record.set(name, value.clone());
        }
    }
    record.delete(facade)?;
    Ok(())
}

/// `EntityAutoServiceRunner.storeEntity` with no service around it: create or update the record
/// and the records nested under it. Returns the primary key values. The ETL loader calls this.
pub(crate) fn store_entity(
    facade: &EntityFacade,
    entity_name: &str,
    parameters: &BTreeMap<String, Value>,
) -> Result<BTreeMap<String, Value>, LibError> {
    // Only the data loader and the ETL loader call this. Their other paths (an upsert, a create-or-update with dummy
    // foreign keys) write the creation fields the source gives, whoever runs the load, so this path does too: which
    // path a record takes must not decide whether its history is kept (plans/archive/Data-Model-Review.md D6).
    let call = AutoCall {
        trusted_load: true,
        from_request: from_request(),
        ..AutoCall::default()
    };
    run_entity(facade, "store", entity_name, parameters, 0, call)
}

fn assign_sequence(facade: &EntityFacade, record: &mut EntityValue, pk_names: &[String]) -> Result<(), LibError> {
    if pk_names.is_empty() || !pk_missing(record, pk_names) {
        return Ok(());
    }
    if pk_names.len() == 1 {
        record.set_sequenced_id_primary(facade)?;
        return Ok(());
    }
    if let Some(last) = pk_names.last() {
        if record.get(last).is_none_or(|value| value.is_null() || is_empty(value)) {
            record.set_sequenced_id_secondary(facade)?;
        }
    }
    Ok(())
}

fn pk_missing(record: &EntityValue, pk_names: &[String]) -> bool {
    pk_names
        .iter()
        .any(|name| record.get(name).is_none_or(|value| value.is_null() || is_empty(value)))
}

fn nest(
    facade: &EntityFacade,
    verb: &str,
    noun: &str,
    parameters: &BTreeMap<String, Value>,
    record: &EntityValue,
    depth: u32,
    call: AutoCall,
) -> Result<(), LibError> {
    let child_verb = if verb == "delete" { "delete" } else { "store" };
    for (key, value) in parameters {
        if reserved(key) {
            continue;
        }
        let children = nested_maps(value);
        if children.is_empty() {
            continue;
        }
        let Some(link) = link_for(facade, noun, key, call.trusted_load)? else {
            if facade.with_entity(key, |_, _, _| Ok(())).is_ok() {
                tracing::warn!(entity = %noun, key = %key, "A nested record is not stored: not a relationship the entity declares and may write");
            }
            continue;
        };
        for mut child in children {
            fill_link(&mut child, parameters, Some(record), &link);
            run_entity(facade, child_verb, &link.entity, &child, depth + 1, call)?;
        }
    }
    Ok(())
}

fn nested_maps(value: &Value) -> Vec<BTreeMap<String, Value>> {
    match value {
        Value::Map(entries) => vec![copy_map(entries)],
        Value::List(items) => items
            .iter()
            .filter_map(|item| match item {
                Value::Map(entries) => Some(copy_map(entries)),
                _ => None,
            })
            .collect(),
        _ => Vec::new(),
    }
}

fn copy_map<'a, I, K>(entries: I) -> BTreeMap<String, Value>
where
    I: IntoIterator<Item = (&'a K, &'a Value)>,
    K: AsRef<str> + 'a,
{
    entries
        .into_iter()
        .map(|(key, value)| (key.as_ref().to_string(), value.clone()))
        .collect()
}

/// Target entity and the `(field, value)` conditions that select `record`'s related rows.
pub(crate) fn related_conditions(
    facade: &EntityFacade,
    parent: &str,
    relationship: &str,
    record: &EntityValue,
) -> Result<(String, Vec<(String, Value)>), LibError> {
    let (entity, pairs, constants) = facade.with_entity(parent, |entity, _, model| {
        let Some(found) = entity.relationship(relationship) else {
            return Err(LibError::new(format!("{parent} has no relationship {relationship}")));
        };
        let target = model.entity(&found.related_entity_name)?;
        let fields = snap_fields(target);
        let pairs = expand_key_map(&found.relationship_type, &found.key_map, &fields);
        let constants: Vec<(String, String)> = found
            .key_values
            .iter()
            .map(|entry| (entry.related.clone(), entry.value.clone()))
            .collect();
        Ok((target.full_name.clone(), pairs, constants))
    })?;
    let mut conditions = Vec::new();
    for (source, target) in pairs {
        conditions.push((target, record.get(&source).cloned().unwrap_or(Value::Null)));
    }
    for (field, value) in constants {
        conditions.push((field, Value::string(&value)));
    }
    Ok((entity, conditions))
}

struct Link {
    entity: String,
    pairs: Vec<(String, String)>,
    constants: Vec<(String, String)>,
    parent_pks: Vec<String>,
    child_fields: BTreeSet<String>,
}

struct FieldSnap {
    name: String,
    is_pk: bool,
}

/// Where the records under `key` of a `parent` record go: the entity of the relationship of that name which the parent
/// declares, one that may be written through it (`mutable`). A load's records (`by_entity`, [`AutoCall::trusted_load`])
/// may name one the model made (the reverse of a relationship that points at the parent) and any other entity too. None
/// for any other key, whose value is not read.
fn link_for(facade: &EntityFacade, parent: &str, key: &str, by_entity: bool) -> Result<Option<Link>, LibError> {
    facade.with_entity(parent, |entity, _, model| {
        let parent_pks = entity
            .pk_field_names()
            .into_iter()
            .map(str::to_string)
            .collect::<Vec<_>>();
        if let Some(relationship) = entity.relationship(key) {
            let key_is_entity = || model.entity(key).is_ok();
            let writable = relationship.mutable && (by_entity || !relationship.is_auto_reverse);
            if writable || (by_entity && key_is_entity()) {
                let target = model.entity(&relationship.related_entity_name)?;
                let fields = snap_fields(target);
                let pairs = expand_key_map(&relationship.relationship_type, &relationship.key_map, &fields);
                let constants = relationship
                    .key_values
                    .iter()
                    .map(|entry| (entry.related.clone(), entry.value.clone()))
                    .collect();
                return Ok(Some(owned_link(
                    target.full_name.clone(),
                    pairs,
                    constants,
                    parent_pks,
                    &fields,
                )));
            }
        }
        if !by_entity {
            return Ok(None);
        }
        if let Ok(target) = model.entity(key) {
            let fields = snap_fields(target);
            return Ok(Some(owned_link(
                target.full_name.clone(),
                Vec::new(),
                Vec::new(),
                parent_pks,
                &fields,
            )));
        }
        Ok(None)
    })
}

fn owned_link(
    entity: String,
    pairs: Vec<(String, String)>,
    constants: Vec<(String, String)>,
    parent_pks: Vec<String>,
    fields: &[FieldSnap],
) -> Link {
    Link {
        entity,
        pairs,
        constants,
        parent_pks,
        child_fields: fields.iter().map(|field| field.name.clone()).collect(),
    }
}

fn snap_fields(entity: &EntityDefinition) -> Vec<FieldSnap> {
    entity
        .fields
        .iter()
        .map(|field| FieldSnap {
            name: field.name.clone(),
            is_pk: field.is_pk,
        })
        .collect()
}

fn expand_key_map(relationship_type: &str, key_map: &[KeyMap], fields: &[FieldSnap]) -> Vec<(String, String)> {
    let pks: Vec<String> = fields
        .iter()
        .filter(|field| field.is_pk)
        .map(|field| field.name.clone())
        .collect();
    let one = relationship_type.starts_with("one");
    if key_map.is_empty() && one {
        return pks.into_iter().map(|pk| (pk.clone(), pk)).collect();
    }
    let single_pk = match pks.as_slice() {
        [pk] if one => Some(pk),
        _ => None,
    };
    if let [map] = key_map {
        let related = match (map.related.as_deref().filter(|value| !value.is_empty()), single_pk) {
            (Some(related), _) => related.to_string(),
            (None, Some(pk)) => pk.clone(),
            (None, None) => map.field_name.clone(),
        };
        return vec![(map.field_name.clone(), related)];
    }
    let names: BTreeSet<&str> = fields.iter().map(|field| field.name.as_str()).collect();
    key_map
        .iter()
        .map(|map| {
            let mut related = map
                .related
                .clone()
                .filter(|value| !value.is_empty())
                .unwrap_or_else(|| map.field_name.clone());
            if let Some(pk) = single_pk.filter(|_| !names.contains(related.as_str())) {
                related = pk.clone();
            }
            (map.field_name.clone(), related)
        })
        .collect()
}

/// Fill a nested record's link to its parent: the related fields from the parent's parameters, else its written
/// `record`; the relationship's constant values; and the parent's primary key fields the child has, from the record, or
/// from the parameters when there is no record yet (an async call checked before it is queued).
fn fill_link(
    child: &mut BTreeMap<String, Value>,
    parent: &BTreeMap<String, Value>,
    record: Option<&EntityValue>,
    link: &Link,
) {
    for (source, target) in &link.pairs {
        if !blank(child.get(target)) {
            continue;
        }
        let value = parent
            .get(source)
            .cloned()
            .or_else(|| record.and_then(|record| record.get(source).cloned()));
        if let Some(value) = value {
            if !is_empty(&value) {
                child.insert(target.clone(), value);
            }
        }
    }
    for (field, value) in &link.constants {
        if blank(child.get(field)) {
            child.insert(field.clone(), Value::string(value));
        }
    }
    for pk in &link.parent_pks {
        if !link.child_fields.contains(pk) || !blank(child.get(pk)) {
            continue;
        }
        let value = match record {
            Some(record) => record.get(pk),
            None => parent.get(pk),
        };
        if let Some(value) = value.filter(|value| !is_empty(value)).cloned() {
            child.insert(pk.clone(), value);
        }
    }
}

fn blank(value: Option<&Value>) -> bool {
    value.is_none_or(is_empty)
}

fn reserved(name: &str) -> bool {
    matches!(
        name,
        "ec" | "_entity" | "authUsername" | "authPassword" | "authUserAccount"
    )
}

fn current_facade() -> Option<EntityFacade> {
    crate::context::ExecutionContext::with_current(|ctx| ctx.factory().entity()).flatten()
}

#[cfg(test)]
#[path = "call_tests.rs"]
mod tests;
