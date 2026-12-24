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

//! `ec.service`: the service call builder (`sync()`, `async()`), the job run builder (`job(name)`), and the future
//! `callFuture()` gives. Each builder method changes the builder and returns it, as Java's. There is no `distribute`
//! effect: a call runs on this server.

use std::collections::BTreeMap;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Mutex, RwLock};

use moqui_lib::object::{HostObject, Value};

use super::{lock_state, method, with_ec, Arg, Call, HostClass, HostError, Ret};
use crate::service::call::CallOptions;

pub(super) static SERVICE_FACADE: HostClass = HostClass {
    name: "host:ServiceFacade",
    methods: &[
        method!(
            "ec.service",
            "lockInTransaction",
            [Text, Text],
            Release,
            lock_in_transaction
        ),
        method!("ec.service", "cleanupExpiredLocks", [], Release, cleanup_expired_locks),
        method!("ec.service", "claimShareZip", [Text], Release, claim_share_zip),
        method!(
            "ec.service",
            "releaseShareZip",
            [Text, Text],
            Release,
            release_share_zip
        ),
        method!("ec.service", "sync", [], sync),
        method!("ec.service", "async", [], async_call),
        method!("ec.service", "job", [Text], job),
        // a generated <service-call>, one crossing for the builder chain (plans/archive/Profiling3.md S3a)
        method!(
            "ec.service",
            "callXml",
            [Text, Int, Value, Parameters, Value, OptText],
            Release,
            call_xml
        ),
    ],
    getters: &[],
    hidden: &[],
    shim_js: None,
    shim_members: &[],
};

pub(super) static SERVICE_CALL: HostClass = HostClass {
    name: "host:ServiceCall",
    methods: &[
        method!("ec.service.sync()", "name", [Text, OptValue, OptValue], name),
        method!("ec.service.sync()", "getServiceName", [], get_service_name),
        method!("ec.service.sync()", "getCurrentParameters", [], get_current_parameters),
        method!("ec.service.sync()", "disableAuthz", [], disable_authz),
        method!("ec.service.sync()", "multi", [Value], multi),
        method!("ec.service.sync()", "throwOnError", [Bool], throw_on_error),
        method!("ec.service.sync()", "ignoreTransaction", [Value], ignore_transaction),
        method!(
            "ec.service.sync()",
            "requireNewTransaction",
            [Value],
            require_new_transaction
        ),
        method!("ec.service.sync()", "transactionTimeout", [Whole], transaction_timeout),
        method!("ec.service.sync()", "distribute", [OptValue], distribute),
        method!("ec.service.sync()", "softValidate", [Value], soft_validate),
        method!(
            "ec.service.sync()",
            "ignorePreviousError",
            [OptValue],
            ignore_previous_error
        ),
        method!("ec.service.sync()", "noRememberParameters", [], no_remember_parameters),
        method!("ec.service.sync()", "generic", [OptValue], generic),
        method!("ec.service.sync()", "optional", [OptValue], optional),
        method!(
            "ec.service.sync()",
            "useTransactionCache",
            [Value],
            use_transaction_cache
        ),
        method!("ec.service.sync()", "parameters", [Parameters], parameters),
        method!("ec.service.sync()", "parameter", [Text, Value], parameter),
        method!("ec.service.sync()", "callFuture", [], Release, call_future),
        method!("ec.service.sync()", "call", [], Release, call),
    ],
    getters: &[],
    hidden: &[],
    shim_js: None,
    shim_members: &[],
};

pub(super) static SERVICE_JOB: HostClass = HostClass {
    name: "host:ServiceJob",
    methods: &[
        method!("ec.service.job()", "parameters", [Value], job_parameters),
        method!("ec.service.job()", "parameter", [Text, Value], job_parameter),
        method!("ec.service.job()", "localOnly", [OptValue], local_only),
        method!("ec.service.job()", "withLock", [OptValue], with_lock),
        method!("ec.service.job()", "run", [], Release, run_job),
    ],
    getters: &[],
    hidden: &[],
    shim_js: None,
    shim_members: &[],
};

pub(super) static SERVICE_FUTURE: HostClass = HostClass {
    name: "host:ServiceFuture",
    methods: &[
        method!("ec.service.sync().callFuture()", "isDone", [], is_done),
        method!("ec.service.sync().callFuture()", "get", [OptWhole], future_get),
    ],
    getters: &[],
    hidden: &[],
    shim_js: None,
    shim_members: &[],
};

struct ServiceCall {
    name: String,
    parameters: BTreeMap<String, Value>,
    options: CallOptions,
    is_async: bool,
    /// `optional()`: the call is an optional call ([`crate::service::optional`]), and `call()` answers
    /// `{out, failure}`.
    optional: bool,
}

/// A call builder's state. A read lock is held while the call runs, so a change from a nested script is refused as
/// "the service call is running" (the `RefCell` borrow of before), and never waits.
type Builder = RwLock<ServiceCall>;

fn fresh(is_async: bool) -> Ret {
    let call = ServiceCall {
        name: String::new(),
        parameters: BTreeMap::new(),
        options: CallOptions::default(),
        is_async,
        optional: false,
    };
    Ret::Object(HostObject::new(Builder::new(call)), &SERVICE_CALL)
}

// No arbitrary script-supplied scope for the infrastructure leases.
fn lock_in_transaction(call: &mut Call<'_>) -> Result<Ret, HostError> {
    let key = call.text(1).unwrap_or_default();
    let scope = match call.text(0).unwrap_or_default() {
        "CallLimit" if key == "all" => "CallLimit",
        "LocationOwner" if !key.is_empty() => "LocationOwner",
        _ => return Err(HostError::message("Unknown transaction lock or empty key")),
    };
    crate::cluster::lock::Name::new(scope, key)
        .lock_in_transaction(&super::entity_facade()?)
        .map_err(HostError::Context)?;
    Ok(Ret::Value(Value::Bool(true)))
}

fn lease_facade() -> Result<crate::entity::EntityFacade, HostError> {
    let facade = super::entity_facade()?;
    crate::entity::fence::check_write(crate::cluster::lock::ENTITY, "lease").map_err(super::entities::lib)?;
    if facade.sim_active() || crate::entity::fence::active() {
        return Err(HostError::message("Leases require a live, unfenced service"));
    }
    Ok(facade)
}

fn cleanup_expired_locks(_: &mut Call<'_>) -> Result<Ret, HostError> {
    crate::cluster::lock::cleanup(&lease_facade()?);
    Ok(Ret::Value(Value::Null))
}

fn claim_share_zip(call: &mut Call<'_>) -> Result<Ret, HostError> {
    let owner =
        crate::cluster::instance_id(super::factory()?.as_ref()).unwrap_or_else(|| std::process::id().to_string());
    let claim = crate::cluster::lock::Name::new("ShareZip", call.text(0).unwrap_or_default())
        .claim(&lease_facade()?, &owner, std::time::Duration::from_secs(300))
        .map_err(HostError::Context)?;
    Ok(Ret::Value(claim.map_or(Value::Null, |held| Value::string(held.token))))
}

fn release_share_zip(call: &mut Call<'_>) -> Result<Ret, HostError> {
    let released = crate::cluster::lock::Name::new("ShareZip", call.text(0).unwrap_or_default())
        .release(&lease_facade()?, call.text(1).unwrap_or_default())
        .map_err(HostError::Context)?;
    Ok(Ret::Value(Value::Bool(released)))
}

fn sync(_: &mut Call<'_>) -> Result<Ret, HostError> {
    Ok(fresh(false))
}

fn async_call(_: &mut Call<'_>) -> Result<Ret, HostError> {
    Ok(fresh(true))
}

/// Change the builder and return it.
fn changed(call: &Call<'_>, change: impl FnOnce(&mut ServiceCall)) -> Result<Ret, HostError> {
    let builder = call.this::<Builder>()?;
    let mut state = builder
        .try_write()
        .map_err(|_| HostError::message("the service call is running"))?;
    change(&mut state);
    Ok(Ret::This)
}

/// A JavaScript boolean argument, `None` for any other value.
fn flag(call: &Call<'_>, index: usize) -> Option<bool> {
    match call.value(index) {
        Some(Value::Bool(flag)) => Some(*flag),
        _ => None,
    }
}

/// Java's three forms of a service name: `name("path.verb#noun")`, `name(verb, noun)` and `name(path, verb, noun)`.
pub(super) fn joined_name(first: &str, second: Option<String>, third: Option<String>) -> String {
    let part = |text: Option<String>| text.filter(|text| !text.is_empty());
    match (part(second), part(third)) {
        (Some(verb), Some(noun)) if first.is_empty() => format!("{verb}#{noun}"),
        (Some(verb), Some(noun)) => format!("{first}.{verb}#{noun}"),
        (Some(noun), None) => format!("{first}#{noun}"),
        (None, _) => first.to_string(),
    }
}

fn name(call: &mut Call<'_>) -> Result<Ret, HostError> {
    let name = joined_name(call.text(0).unwrap_or_default(), call.opt_text(1), call.opt_text(2));
    changed(call, |state| state.name = name)
}

/// Java's `getServiceName()`.
fn get_service_name(call: &mut Call<'_>) -> Result<Ret, HostError> {
    let builder = call.this::<Builder>()?;
    let name = running(&builder)?.name.clone();
    Ok(name.into())
}

/// Java's `getCurrentParameters()`: the parameters set so far.
fn get_current_parameters(call: &mut Call<'_>) -> Result<Ret, HostError> {
    let builder = call.this::<Builder>()?;
    let entries: moqui_lib::object::ValueMap = running(&builder)?
        .parameters
        .iter()
        .map(|(name, value)| (name.clone(), value.clone()))
        .collect();
    Ok(Ret::Value(Value::Map(entries)))
}

fn disable_authz(call: &mut Call<'_>) -> Result<Ret, HostError> {
    super::refuse_locked_authz()?;
    changed(call, |state| state.options.disable_authz = true)
}

/// `multi(true)`: one call for each row of `name_N` parameters, in one transaction, as Java's multi form submit.
fn multi(call: &mut Call<'_>) -> Result<Ret, HostError> {
    let on = flag(call, 0).unwrap_or(false);
    changed(call, |state| state.options.multi = on)
}

/// Preserve typed errors for protocol adapters; legacy message/result behavior remains the default.
fn throw_on_error(call: &mut Call<'_>) -> Result<Ret, HostError> {
    let on = call.bool(0).unwrap_or(false);
    changed(call, |state| state.options.throw_on_error = on)
}

fn ignore_transaction(call: &mut Call<'_>) -> Result<Ret, HostError> {
    let on = flag(call, 0);
    changed(call, |state| state.options.ignore_transaction = on)
}

fn require_new_transaction(call: &mut Call<'_>) -> Result<Ret, HostError> {
    let on = flag(call, 0);
    changed(call, |state| state.options.require_new_transaction = on)
}

fn transaction_timeout(call: &mut Call<'_>) -> Result<Ret, HostError> {
    let seconds = i64::from(call.int(0).unwrap_or_default());
    changed(call, |state| {
        state.options.timeout = u64::try_from(seconds).ok().map(std::time::Duration::from_secs);
    })
}

/// `distribute(true)`: Java sends the call to another server of a cluster. This port runs a call on this server's
/// service workers, so the call is the same as without it.
fn distribute(_: &mut Call<'_>) -> Result<Ret, HostError> {
    Ok(Ret::This)
}

/// `softValidate(true)`: input that fails validation is danger messages, not errors, and the call returns no results.
fn soft_validate(call: &mut Call<'_>) -> Result<Ret, HostError> {
    let on = flag(call, 0).unwrap_or(true);
    changed(call, |state| state.options.soft_validate = on)
}

/// `ignorePreviousError(true)`: run even with errors already in the message facade; they come back after.
fn ignore_previous_error(call: &mut Call<'_>) -> Result<Ret, HostError> {
    let on = flag(call, 0).unwrap_or(true);
    changed(call, |state| state.options.ignore_previous_error = on)
}

/// `noRememberParameters()`: the artifact hit of this call does not keep its parameters.
fn no_remember_parameters(call: &mut Call<'_>) -> Result<Ret, HostError> {
    changed(call, |state| state.options.no_remember_parameters = true)
}

/// `generic()`: a generic tool's call of a service the request names, so an entity-auto service of an entity no generic
/// write takes is refused ([`crate::service::call::generic_entity_refusal`]).
fn generic(call: &mut Call<'_>) -> Result<Ret, HostError> {
    let on = flag(call, 0).unwrap_or(true);
    changed(call, |state| state.options.generic = on)
}

/// `optional()`, `optional(true)`: an optional call ([`crate::service::optional`]): it runs in a transaction of its own,
/// its refusal or failure is taken back out of the message facade, and `call()` answers `{out, failure}`, `failure`
/// null when it worked, else `{kind, code, reason}`.
fn optional(call: &mut Call<'_>) -> Result<Ret, HostError> {
    let on = flag(call, 0).unwrap_or(true);
    changed(call, |state| state.optional = on)
}

fn use_transaction_cache(call: &mut Call<'_>) -> Result<Ret, HostError> {
    let on = flag(call, 0);
    changed(call, |state| state.options.use_transaction_cache = on)
}

/// Add the entries of a map. `ec.context` is the whole context, read from the stack as `context` reads it.
fn parameters(call: &mut Call<'_>) -> Result<Ret, HostError> {
    let entries = match call.arg(0) {
        Arg::WholeContext => match declared_from_context(call)? {
            Some(entries) => entries,
            None => {
                let name = {
                    let builder = call.this::<Builder>()?;
                    let state = builder
                        .try_read()
                        .map_err(|_| HostError::message("the service call is running"))?;
                    state.name.clone()
                };
                undeclared_context(call, &name)?
            }
        },
        // a plain object, or an entity value whose fields are the parameters
        _ => match crate::script::value_map(&call.value_or_null(0)) {
            Some(entries) => entries,
            None => return Ok(Ret::This),
        },
    };
    changed(call, |state| state.parameters.extend(entries))
}

/// The in-parameters of the named service read from the context, when they are all the call can use
/// ([`crate::service::call::context_in_params`]); None when the whole context is needed.
fn declared_from_context(call: &mut Call<'_>) -> Result<Option<moqui_lib::object::ValueMap>, HostError> {
    let (name, multi) = {
        let builder = call.this::<Builder>()?;
        let state = builder
            .try_read()
            .map_err(|_| HostError::message("the service call is running"))?;
        (state.name.clone(), state.options.multi)
    };
    declared_for(call, &name, multi)
}

/// The whole context for a call of the service `name` that has no declared parameters to choose from it: every value but
/// bytes, and no map or list of maps where the service would store them
/// ([`crate::service::call::context_without_maps`]).
fn undeclared_context(call: &mut Call<'_>, name: &str) -> Result<moqui_lib::object::ValueMap, HostError> {
    let mut visible = call.ops.whole_context()?;
    let no_maps = crate::service::call::context_without_maps(name);
    let holds_maps = |value: &Value| match value {
        Value::Map(_) => true,
        Value::List(items) => items.iter().any(|item| matches!(item, Value::Map(_))),
        _ => false,
    };
    visible.retain(|_, value| !matches!(value, Value::Bytes(_)) && !(no_maps && holds_maps(value)));
    Ok(visible)
}

/// [`declared_from_context`] of the service `name`: a multi call reads each row's `name_N`, which only the whole
/// context has.
fn declared_for(
    call: &mut Call<'_>,
    name: &str,
    multi: bool,
) -> Result<Option<moqui_lib::object::ValueMap>, HostError> {
    if multi {
        return Ok(None);
    }
    let Some(params) = crate::service::call::context_in_params(name) else {
        return Ok(None);
    };
    // the values the script holds are written back first, as the whole context's read does
    if call.ops.flush(super::FlushBefore::Keep).is_err() {
        return Ok(None);
    }
    let names = params
        .iter()
        .map(|param| param.name.as_str())
        .filter(|name| !name.is_empty())
        .chain(crate::service::call::CALL_INPUT_NAMES);
    let mut entries = moqui_lib::object::ValueMap::default();
    for name in names {
        if entries.contains_key(name) {
            continue;
        }
        match crate::script::context_value(name) {
            Some(Value::Bytes(_)) | None => {}
            Some(value) => {
                entries.insert(name.to_string(), value);
            }
        }
    }
    Ok(Some(entries))
}

fn parameter(call: &mut Call<'_>) -> Result<Ret, HostError> {
    let name = call.text(0).unwrap_or_default().to_string();
    let value = call.value_or_null(1);
    changed(call, |state| {
        state.parameters.insert(name, value);
    })
}

/// The builder's state for the call, read-locked; a change under way is refused.
fn running<'a>(builder: &'a Builder) -> Result<std::sync::RwLockReadGuard<'a, ServiceCall>, HostError> {
    builder
        .try_read()
        .map_err(|_| HostError::message("the service call is running"))
}

/// Start the service on a service worker and return a future for its out parameters.
fn call_future(call: &mut Call<'_>) -> Result<Ret, HostError> {
    let builder = call.this::<Builder>()?;
    let state = running(&builder)?;
    match crate::service::call::start_future(&state.name, &state.parameters) {
        Ok(future) => Ok(Ret::Object(HostObject::new(Mutex::new(future)), &SERVICE_FUTURE)),
        Err(err) => {
            let (message, kind) = (err.message().to_string(), err.kind());
            with_ec(|ec| ec.message().add_failure(message, kind))?;
            Ok(Ret::Value(Value::Null))
        }
    }
}

/// Run the service. As Java's, a failure of its body is in the message facade and the result is the results as they
/// were, empty. An authorization failure is thrown, with its kind, as Java's `ArtifactAuthorizationException` passes
/// through the script. Another error of the call, which Java throws too (an unknown service), is added to the message
/// facade and the result is null. Either way the generated code's `hasError()` check decides.
fn call(call: &mut Call<'_>) -> Result<Ret, HostError> {
    let builder = call.this::<Builder>()?;
    // the parameters of a plain call go with it, validated in place, not copied: a builder is called once
    let owned = {
        let mut state = builder
            .try_write()
            .map_err(|_| HostError::message("the service call is running"))?;
        let plain = !state.is_async && !state.options.multi && !state.options.throw_on_error;
        plain.then(|| std::mem::take(&mut state.parameters))
    };
    let state = running(&builder)?;
    if state.optional {
        if state.is_async {
            return Err(HostError::message(
                "an async call cannot be optional: it gives no results",
            ));
        }
        // a multi call's rows run in the caller's transaction, which a failing row marks for rollback
        if state.options.multi {
            return Err(HostError::message(
                "a multi call cannot be optional: its rows run in the caller's transaction",
            ));
        }
        let parameters = owned.unwrap_or_else(|| state.parameters.clone());
        return Ok(Ret::Value(
            crate::service::optional::call(&state.name, parameters, &state.options).to_value(),
        ));
    }
    if state.is_async {
        if let Err(err) = crate::service::call::async_call(&state.name, &state.parameters) {
            let (message, kind) = (err.message().to_string(), err.kind());
            with_ec(|ec| ec.message().add_failure(message, kind))?;
        }
        return Ok(Ret::Value(Value::Null));
    }
    let _fixture = if state.options.disable_authz {
        with_ec(crate::context::ExecutionContext::spec_call_fixture)?
    } else {
        None
    };
    let called = if state.options.multi {
        crate::service::call::sync_multi(&state.name, &state.parameters, &state.options)
    } else if state.options.throw_on_error {
        crate::service::call::sync_checked(&state.name, &state.parameters, &state.options)
    } else {
        crate::service::call::sync_with_owned(&state.name, owned.unwrap_or_default(), &state.options)
    };
    match called {
        Ok(results) => Ok(Ret::Value(Value::Map(results.into_iter().collect()))),
        // the framework's authorization failure passes an ignore-error, as Java's `ArtifactAuthorizationException`
        Err(err) if state.options.throw_on_error || err.denied().is_some() => Err(HostError::Context(err)),
        Err(err) => {
            // the client sees the message; the server log has where it came from
            tracing::error!(target: "moqui_core::script::runtime::services", "Service {} failed: {}", state.name, err.diagnostic());
            let message = crate::context::client_text(&err.to_string());
            with_ec(|ec| ec.message().add_failure(message, err.kind()))?;
            Ok(Ret::Value(Value::Null))
        }
    }
}

/// The bits of [`call_xml`]'s options, as XmlActions.js's service-call macro sets them.
const XML_DISABLE_AUTHZ: i32 = 1;
const XML_MULTI: i32 = 2;
const XML_IGNORE_TRANSACTION: i32 = 4;
const XML_REQUIRE_NEW: i32 = 8;
const XML_SETS_CACHE: i32 = 16;
const XML_CACHE: i32 = 32;
/// `optional="true"`: an optional call ([`crate::service::optional`]); the result is `{out, failure}`.
const XML_OPTIONAL: i32 = 64;
/// `ignore-error="true"`: the actions go on after a call that failed.
const XML_IGNORE_ERROR: i32 = 128;

/// `ec.service.callXml(name, flags, timeout, inMap, fields, outMap)`: a generated `<service-call>` in one crossing, where
/// the builder chain (`sync().name(..)`, an option each, `.parameters(..)`, a `.parameter(..)` each, `.call()`) was five
/// or more (plans/archive/Profiling3.md S3a). `flags` are the options' bits, `timeout` the transaction timeout in seconds
/// or null, `inMap` the in-map (`ec.context` is the whole context, read as `parameters` reads it) or null, and `fields`
/// the field-maps as an object or null, over the in-map. `outMap` is the name of the out-map, `context` for the context
/// itself: what the request sent under a name the results are to set is dropped ([`drop_request`]). The result is
/// `call()`'s, or with `optional="true"` an optional call's `{out, failure}`.
fn call_xml(call: &mut Call<'_>) -> Result<Ret, HostError> {
    let name = call.text_or_empty(0);
    let flags = call.int(1).unwrap_or(0);
    let on = |bit: i32| flags & bit != 0;
    if on(XML_DISABLE_AUTHZ) {
        super::refuse_locked_authz()?;
    }
    let mut options = CallOptions {
        disable_authz: on(XML_DISABLE_AUTHZ),
        multi: on(XML_MULTI),
        ..CallOptions::default()
    };
    if on(XML_IGNORE_TRANSACTION) {
        options.ignore_transaction = Some(true);
    }
    if on(XML_REQUIRE_NEW) {
        options.require_new_transaction = Some(true);
    }
    if on(XML_SETS_CACHE) {
        options.use_transaction_cache = Some(on(XML_CACHE));
    }
    let seconds = match call.value(2) {
        Some(Value::I32(seconds)) => Some(i64::from(*seconds)),
        Some(Value::I64(seconds)) => Some(*seconds),
        // a whole number of seconds, as transactionTimeout takes it
        #[allow(clippy::cast_possible_truncation)]
        Some(Value::F64(seconds)) if seconds.is_finite() => Some(*seconds as i64),
        _ => None,
    };
    if let Some(seconds) = seconds {
        options.timeout = u64::try_from(seconds).ok().map(std::time::Duration::from_secs);
    }
    let mut parameters: BTreeMap<String, Value> = BTreeMap::new();
    match call.arg(3) {
        Arg::WholeContext => {
            let entries = match declared_for(call, &name, options.multi)? {
                Some(entries) => entries,
                None => undeclared_context(call, &name)?,
            };
            parameters.extend(entries);
        }
        _ => {
            if let Some(entries) = crate::script::value_map(&call.value_or_null(3)) {
                parameters.extend(entries);
            }
        }
    }
    if let Some(fields) = crate::script::value_map(&call.value_or_null(4)) {
        parameters.extend(fields);
    }
    if on(XML_OPTIONAL) {
        if options.multi {
            return Err(HostError::message(
                "a multi call cannot be optional: its rows run in the caller's transaction",
            ));
        }
        let answer = crate::service::optional::call(&name, parameters, &options);
        // with errors standing it did not run, and the actions return
        if !crate::service::util::has_error() {
            drop_request(call, &name, answer.out.as_ref())?;
        }
        return Ok(Ret::Value(answer.to_value()));
    }
    let called = if options.multi {
        crate::service::call::sync_multi(&name, &parameters, &options)
    } else {
        crate::service::call::sync_with_owned(&name, parameters, &options)
    };
    // after a plain call that failed the actions return, and the answer to the error may pass on what was sent
    let goes_on = on(XML_IGNORE_ERROR) || (called.is_ok() && !crate::service::util::has_error());
    if goes_on {
        drop_request(call, &name, called.as_ref().ok())?;
    }
    match called {
        Ok(results) => Ok(Ret::Value(Value::Map(results.into_iter().collect()))),
        Err(err) if err.denied().is_some() => Err(HostError::Context(err)),
        Err(err) => {
            tracing::error!(target: "moqui_core::script::runtime::services", "Service {name} failed: {}", err.diagnostic());
            let message = crate::context::client_text(&err.to_string());
            with_ec(|ec| ec.message().add_failure(message, err.kind()))?;
            Ok(Ret::Value(Value::Null))
        }
    }
}

/// [`crate::script::drop_request_values`] for a generated call of `service` that gave `results` (none when it
/// failed and the actions go on).
fn drop_request(call: &Call<'_>, service: &str, results: Option<&BTreeMap<String, Value>>) -> Result<(), HostError> {
    let Some(out_map) = call.text(5).filter(|name| !name.is_empty()) else {
        return Ok(());
    };
    crate::script::drop_request_values(out_map, |names| {
        crate::service::call::left_out(service, names, |name| {
            results.is_some_and(|results| results.contains_key(name))
        })
    })
    .map_err(HostError::Context)
}

/// A job run builder's state: the job, the parameters over its own, and whether the run takes the job's lock.
struct JobRun {
    job_name: String,
    parameters: Mutex<BTreeMap<String, Value>>,
    locked: AtomicBool,
}

/// `ec.service.job(jobName)`: a builder for running a `ServiceJob` now, outside its schedule, as Java's `ServiceCallJob`.
fn job(call: &mut Call<'_>) -> Result<Ret, HostError> {
    let run = JobRun {
        job_name: call.text(0).unwrap_or_default().to_string(),
        parameters: Mutex::new(BTreeMap::new()),
        locked: AtomicBool::new(false),
    };
    Ok(Ret::Object(HostObject::new(run), &SERVICE_JOB))
}

fn job_parameters(call: &mut Call<'_>) -> Result<Ret, HostError> {
    let run = call.this::<JobRun>()?;
    if let Some(entries) = crate::script::value_map(&call.value_or_null(0)) {
        lock_state(&run.parameters, "service job")?.extend(entries);
    }
    Ok(Ret::This)
}

fn job_parameter(call: &mut Call<'_>) -> Result<Ret, HostError> {
    let run = call.this::<JobRun>()?;
    let name = call.text(0).unwrap_or_default().to_string();
    lock_state(&run.parameters, "service job")?.insert(name, call.value_or_null(1));
    Ok(Ret::This)
}

/// Java's: run on this server, not on another of the cluster. A job here always runs on this server.
fn local_only(_: &mut Call<'_>) -> Result<Ret, HostError> {
    Ok(Ret::This)
}

/// `withLock()`, `withLock(true)`: the run takes the job's lock as a scheduled run does, and is refused while another
/// run holds it ([`crate::service::run_job_now_locked`]).
fn with_lock(call: &mut Call<'_>) -> Result<Ret, HostError> {
    let on = flag(call, 0).unwrap_or(true);
    call.this::<JobRun>()?.locked.store(on, Ordering::Relaxed);
    Ok(Ret::This)
}

/// Start the job with the job's own parameters and these over them; its run id. A job that cannot start (no such job,
/// a full pool, its lock held for a locked run) is an error in the message facade and the result is null, as a failed
/// service call is.
fn run_job(call: &mut Call<'_>) -> Result<Ret, HostError> {
    let run = call.this::<JobRun>()?;
    let parameters = lock_state(&run.parameters, "service job")?.clone();
    let started = if run.locked.load(Ordering::Relaxed) {
        crate::service::run_job_now_locked(&run.job_name, &parameters)
    } else {
        crate::service::run_job_now(&run.job_name, &parameters)
    };
    match started {
        Ok(run_id) => Ok(run_id.into()),
        Err(err) => {
            tracing::error!(target: "moqui_core::script::runtime::services", "Service job {} did not start: {}", run.job_name, err.diagnostic());
            let message = crate::context::client_text(&err.to_string());
            with_ec(|ec| ec.message().add_failure(message, err.kind()))?;
            Ok(Ret::Value(Value::Null))
        }
    }
}

type Future = Mutex<crate::service::ServiceFuture>;

fn is_done(call: &mut Call<'_>) -> Result<Ret, HostError> {
    let future = call.this::<Future>()?;
    let done = lock_state(&future, "service future")?.is_done();
    Ok(done.into())
}

/// The out parameters. With a timeout in milliseconds, or with none the time the script has left, a call that is not
/// done in time throws.
fn future_get(call: &mut Call<'_>) -> Result<Ret, HostError> {
    let future = call.this::<Future>()?;
    let limit = match call.int(0) {
        Some(millis) => Some(std::time::Duration::from_millis(u64::try_from(millis).unwrap_or(0))),
        // No limit given waits as long as the script may still run.
        None => crate::script::runtime::script_time_remaining(),
    };
    let outcome = lock_state(&future, "service future")?.get(limit);
    match outcome {
        Ok(Some(results)) => Ok(Ret::Value(Value::Map(results.into_iter().collect()))),
        Ok(None) => Err(HostError::message("the service call did not finish in time")),
        Err(err) => Err(HostError::Context(err)),
    }
}
