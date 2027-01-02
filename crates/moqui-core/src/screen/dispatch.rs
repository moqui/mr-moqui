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

//! Rust bodies for the `rest.xml` transitions.

use std::collections::BTreeMap;
use std::time::Instant;

use moqui_lib::object::Value;

use super::definition::TransitionDef;
use crate::context::{Error, ErrorKind, ExecutionContext};
use crate::entity::{query_rest, EntityFacade};
use crate::user::{self, login_user, logout, CODE_NOT_VALID, FACTOR_INFO, SEND_CODE, VALIDATE_CODE};
use crate::web::{self, WebRequest};

const ENTITY_AUTH: &str = "Authentication required for entity REST operations";

pub(crate) struct Call<'a> {
    pub request: &'a WebRequest,
    pub transition: &'a TransitionDef,
    pub extra: &'a [String],
    pub parameters: &'a BTreeMap<String, Value>,
    pub json_list: Option<&'a [Value]>,
    pub login_error: Option<&'a str>,
    pub started: Instant,
}

/// The screen whose transitions are the REST API.
pub(crate) const REST_SCREEN: &str = "/webroot/rest.xml";

/// Run the wired body for a `rest.xml` transition. `None` means the transition is not wired, so
/// the caller runs its XML actions and response.
pub(crate) fn run(call: &Call<'_>) -> Result<Option<bool>, Error> {
    // Only the REST screen has Rust bodies. Another screen's transition of the same name is its own.
    if !call.transition.screen_location.ends_with(REST_SCREEN) {
        return Ok(None);
    }
    let name = call.transition.name.as_str();
    let sent = match name {
        "e1" | "v1" => entity_rest(call, false)?,
        "m1" => entity_rest(call, true)?,
        "s1" => service_rest(call)?,
        "login" => login(call)?,
        "logout" => logout_transition(call)?,
        "sendOtp" => send_otp(call)?,
        "verifyOtp" => verify_otp(call)?,
        "sm" => crate::service::receive_rest_message(call.request, call.extra)?,
        "entity.raml" | "master.raml" | "service.raml" => {
            web::send_json_error(404, "RAML is not built");
            true
        }
        "entity.swagger" | "master.swagger" => {
            web::send_json_error(404, "Swagger is not built");
            true
        }
        "entity.json" => super::schema::entity_json(call, false)?,
        "master.json" => super::schema::entity_json(call, true)?,
        "service.swagger" => super::schema::service_swagger(call)?,
        _ => return Ok(None),
    };
    Ok(Some(sent))
}

fn entity_rest(call: &Call<'_>, master: bool) -> Result<bool, Error> {
    if let Some(error) = call.login_error {
        web::send_json_error(401, error);
        return Ok(true);
    }
    if user::current_username()?.is_none() {
        web::send_json_error(401, ENTITY_AUTH);
        return Ok(true);
    }
    let Some(entity_name) = call.extra.first() else {
        web::send_json_error(400, "No entity name or alias specified in path");
        return Ok(true);
    };
    let facade = facade()?;
    let verb = effective_verb(call.request);
    query_rest::begin_page_info();
    let result = match call.json_list {
        Some(items) => entity_list(&facade, &verb, entity_name, call, master, items),
        None => entity_one(&facade, &verb, entity_name, call.parameters, call.extra, master),
    };
    finish_entity(call.started, result);
    Ok(true)
}

fn entity_one(
    facade: &EntityFacade,
    verb: &str,
    entity_name: &str,
    parameters: &BTreeMap<String, Value>,
    extra: &[String],
    master: bool,
) -> Result<Value, Error> {
    let mut parameters = parameters.clone();
    put_rest_path(&mut parameters, extra, master);
    facade.rest(verb, entity_name, &parameters).map_err(Error::from)
}

fn entity_list(
    facade: &EntityFacade,
    verb: &str,
    entity_name: &str,
    call: &Call<'_>,
    master: bool,
    items: &[Value],
) -> Result<Value, Error> {
    check_list_size(items)?;
    let mut out = Vec::new();
    for item in items {
        let Value::Map(map) = item else {
            return Err(Error::new("JSON list elements must be objects"));
        };
        let mut parameters = call.parameters.clone();
        for (key, value) in map {
            parameters.insert(key.clone(), value.clone());
        }
        out.push(entity_one(facade, verb, entity_name, &parameters, call.extra, master)?);
    }
    Ok(Value::List(out))
}

fn finish_entity(started: Instant, result: Result<Value, Error>) {
    match result {
        Ok(value) => {
            page_headers();
            note_runtime(started);
            web::send_json_response(value);
        }
        Err(err) => {
            let _ = query_rest::take_page_info();
            web::send_json_error_of(&err);
        }
    }
}

fn service_rest(call: &Call<'_>) -> Result<bool, Error> {
    user::session::note_page(false);
    if let Some(error) = call.login_error {
        web::send_json_error(401, error);
        return Ok(true);
    }
    // The overridden method, for the path authorization as well as the method that runs, as Java.
    let verb = effective_verb(call.request);
    query_rest::begin_page_info();
    let result = match call.json_list {
        Some(items) => service_list(call, &verb, items),
        None => service_one(call.extra, call.parameters, &verb),
    };
    match result {
        Ok(value) => {
            let errors = message_errors();
            if !errors.is_empty() {
                let _ = query_rest::take_page_info();
                // As Java's REST API, errors the service added (a refusal) are 400; a fault (its body threw) is 500, as
                // in any JSON answer (MD5-5).
                web::send_json_error(web::error_status(), &errors.join("\n"));
            } else {
                page_headers();
                note_runtime(call.started);
                web::send_json_response(value);
            }
        }
        Err(err) => {
            let _ = query_rest::take_page_info();
            web::send_json_error_of(&err);
        }
    }
    Ok(true)
}

fn service_one(extra: &[String], parameters: &BTreeMap<String, Value>, verb: &str) -> Result<Value, Error> {
    let path: Vec<&str> = extra.iter().map(String::as_str).collect();
    crate::service::run(&path, verb, parameters)
}

/// The most elements a JSON list as the body of a REST request may have, each of them one call: as many as the rows of
/// one page of entity REST.
const MAX_LIST_CALLS: usize = 1000;

/// Refuse a list of more than [`MAX_LIST_CALLS`] elements, before its first call.
pub(super) fn check_list_size(items: &[Value]) -> Result<(), Error> {
    if items.len() <= MAX_LIST_CALLS {
        return Ok(());
    }
    Err(Error::of_kind(
        ErrorKind::BadRequest,
        format!(
            "The JSON list has {} elements and a request may have {MAX_LIST_CALLS}: send them in several requests",
            items.len()
        ),
    ))
}

fn service_list(call: &Call<'_>, verb: &str, items: &[Value]) -> Result<Value, Error> {
    check_list_size(items)?;
    let mut out = Vec::new();
    for item in items {
        let Value::Map(map) = item else {
            return Err(Error::new("JSON list elements must be objects"));
        };
        let mut parameters = call.parameters.clone();
        for (key, value) in map {
            parameters.insert(key.clone(), value.clone());
        }
        out.push(service_one(call.extra, &parameters, verb)?);
    }
    Ok(Value::List(out))
}

/// A user who needs a second factor gets the factor info back instead of a login, unless a valid
/// `code` came with the password. With `createLoginKey=true` a login also answers a new `loginKey` for the
/// `login_key` header (an addition to Java's: the terminal client keeps a key, never the password); with a
/// `deviceName` too, the key is that device's, in the user's device list (plans/archive/Mobile-Desktop.md, MD3).
fn login(call: &Call<'_>) -> Result<bool, Error> {
    let key = truthy(call.parameters.get("createLoginKey")).then(|| text_param(call.parameters, "deviceName"));
    let username = text_param(call.parameters, "username");
    let password = text_param(call.parameters, "password");
    let code = text_param(call.parameters, "code");
    let checked = if code.is_empty() {
        login_user(&username, &password)
    } else {
        user::login_user_with_code_to_come(&username, &password)
    };
    if let Err(err) = checked {
        refuse_sign_in(&err);
        return Ok(true);
    }
    let pending = user::session::session_attribute_flag(user::AUTHC_FACTOR_REQUIRED);
    match user::signin_core::after_password(user::signin_core::path::LOGIN_FORM, pending) {
        user::signin_core::AfterPassword::SignedIn => {
            let logged_in = user::current_username()?.is_some();
            send_logged_in(logged_in, key.as_deref().filter(|_| logged_in));
            return Ok(true);
        }
        user::signin_core::AfterPassword::AskCode => {}
        user::signin_core::AfterPassword::SignedOut | user::signin_core::AfterPassword::Refused => {
            web::send_json_error(401, user::signin_core::REFUSAL);
            return Ok(true);
        }
    }
    if !code.is_empty() {
        let Some(validated) = call_user_service(VALIDATE_CODE, &[("code", &code)])? else {
            return Ok(true);
        };
        if truthy(validated.get("verified")) {
            let verified_user = text_param(&validated, "username");
            match user::internal_login_user_verified(&verified_user, true) {
                Ok(()) => send_logged_in(true, key.as_deref()),
                Err(err) => refuse_sign_in(&err),
            }
            return Ok(true);
        }
        add_message(CODE_NOT_VALID);
    }
    if let Some(info) = call_user_service(FACTOR_INFO, &[])? {
        web::send_json_response(Value::Map(info.into_iter().collect()));
    }
    Ok(true)
}

/// Send a code for one of the pre-authenticated user's factors. The service's out-parameters are
/// the response, with its errors added as `ec.web.sendJsonResponse` does.
fn send_otp(call: &Call<'_>) -> Result<bool, Error> {
    let factor_id = text_param(call.parameters, "factorId");
    let parameters = BTreeMap::from([("factorId".to_string(), Value::string(factor_id))]);
    let result = crate::service::sync(SEND_CODE, &parameters).unwrap_or_default();
    web::send_json_response(Value::Map(result.into_iter().collect()));
    Ok(true)
}

/// Finish a login the password started: a valid code logs the pre-authenticated user in.
fn verify_otp(call: &Call<'_>) -> Result<bool, Error> {
    if user::pre_authenticated(user::Step::SignIn)?.is_none() {
        web::send_json_error(401, "No user pre-authenticated, cannot send code");
        return Ok(true);
    }
    let code = text_param(call.parameters, "code");
    let parameters = BTreeMap::from([("code".to_string(), Value::string(code))]);
    // ignore-error="true": an error is logged and cleared, and the code counts as not valid.
    let validated = crate::service::sync(VALIDATE_CODE, &parameters);
    let errors = message_errors();
    if !errors.is_empty() {
        tracing::warn!("Ignoring error running service {VALIDATE_CODE}: {}", errors.join("\n"));
        ExecutionContext::with_current(|ec| ec.message().clear());
    }
    let validated = validated.unwrap_or_default();
    if !truthy(validated.get("verified")) {
        let message = crate::l10n::localize(CODE_NOT_VALID).unwrap_or_else(|_| CODE_NOT_VALID.to_string());
        web::send_json_error(403, &message);
        return Ok(true);
    }
    let verified_user = text_param(&validated, "username");
    match user::internal_login_user_verified(&verified_user, true) {
        Ok(()) => send_logged_in(true, None),
        Err(err) => refuse_sign_in(&err),
    }
    Ok(true)
}

/// The answer to a sign-in that is refused, at its password or once its code was right: a 401 with the reason.
fn refuse_sign_in(err: &Error) {
    web::record_login_error(err.message());
    web::send_json_error(401, err.message());
}

/// Call a user service. Errors it leaves stop the transition with a 401 carrying them, the
/// response a transition that returns early on an error gives a JSON client here.
fn call_user_service(name: &str, pairs: &[(&str, &str)]) -> Result<Option<BTreeMap<String, Value>>, Error> {
    let parameters = pairs
        .iter()
        .map(|(key, value)| ((*key).to_string(), Value::string(*value)))
        .collect();
    let result = crate::service::sync(name, &parameters);
    let errors = message_errors();
    if !errors.is_empty() {
        web::send_json_error(401, &errors.join("\n"));
        return Ok(None);
    }
    Ok(Some(result?))
}

/// `{loggedIn}`, and with `key` a new login key for the user: a device's (`get_device_key`) when `key` names one, else
/// one at the conf's expiry (`get_login_key`). A key that could not be made is logged and left out, and the login
/// stands.
fn send_logged_in(logged_in: bool, key: Option<&str>) {
    let mut map = indexmap::IndexMap::default();
    map.insert("loggedIn".to_string(), Value::Bool(logged_in));
    if let Some(device) = key {
        user::session::note_app_signed_in();
        let made = if device.trim().is_empty() {
            user::get_login_key(None)
        } else {
            user::get_device_key(device)
        };
        match made {
            Ok(login_key) => {
                map.insert("loginKey".to_string(), Value::string(login_key));
            }
            Err(err) => tracing::error!("Login key for the REST login not made: {err}"),
        }
    }
    web::send_json_response(Value::Map(map));
}

fn add_message(text: &str) {
    let text = crate::l10n::localize(text).unwrap_or_else(|_| text.to_string());
    ExecutionContext::with_current(|ec| ec.message().add_message(text));
}

fn truthy(value: Option<&Value>) -> bool {
    match value {
        Some(Value::Bool(flag)) => *flag,
        Some(Value::String(text)) => text == "true",
        _ => false,
    }
}

/// With `revokeLoginKey=true`, the login key the request signed in with (its `login_key` header) ends too: a device
/// signing out (plans/archive/Mobile-Desktop.md, MD3).
fn logout_transition(call: &Call<'_>) -> Result<bool, Error> {
    if user::current_username()?.is_some() {
        // the sign-out goes ahead whether or not the key could be ended; the client hears which
        let mut not_revoked = None;
        if truthy(call.parameters.get("revokeLoginKey")) {
            if let Some(key) = call.request.header("login_key") {
                if let Err(err) = user::revoke_login_key(key) {
                    tracing::error!("Login key not revoked at logout: {err}");
                    not_revoked = Some(err);
                }
            }
        }
        logout()?;
        if not_revoked.is_some() {
            web::send_json_error(500, "Logged out, but the login key was not revoked");
            return Ok(true);
        }
        web::send_text_response("successful");
    } else {
        web::send_text_response("no_user");
    }
    Ok(true)
}

/// Java's `PathNode.effectiveRequestMethod`: a POST takes the method in `X-HTTP-Method-Override`.
fn effective_verb(request: &WebRequest) -> String {
    let method = request.method.to_ascii_lowercase();
    if method == "post" {
        if let Some(over) = request.header("x-http-method-override") {
            let over = over.trim();
            if !over.is_empty() {
                return over.to_ascii_lowercase();
            }
        }
    }
    method
}

fn put_rest_path(parameters: &mut BTreeMap<String, Value>, extra: &[String], master: bool) {
    let path: Vec<Value> = extra.iter().skip(1).map(Value::string).collect();
    parameters.insert("path".to_string(), Value::List(path));
    if master {
        parameters.insert("masterNameInPath".to_string(), Value::Bool(true));
    }
}

fn facade() -> Result<EntityFacade, Error> {
    ExecutionContext::with_current(|ec| ec.factory().entity())
        .flatten()
        .ok_or_else(|| Error::new("no entity facade is installed"))
}

fn text_param(parameters: &BTreeMap<String, Value>, name: &str) -> String {
    parameters
        .get(name)
        .map(moqui_lib::object::to_plain_string)
        .unwrap_or_default()
}

fn message_errors() -> Vec<String> {
    // Java's `errorsString`: a validation error written with its field, form and service.
    ExecutionContext::with_current(|ec| ec.message().errors_text()).unwrap_or_default()
}

/// The `X-Page-*` headers for the page info the last REST find recorded, if any.
fn page_headers() {
    if let Some(page) = query_rest::take_page_info() {
        header_i64("X-Total-Count", page.total);
        if page.count_only {
            return;
        }
        header_i64("X-Page-Index", page.index);
        header_i64("X-Page-Size", page.size);
        header_i64("X-Page-Max-Index", page.max_index);
        header_i64("X-Page-Range-Low", page.range_low);
        header_i64("X-Page-Range-High", page.range_high);
    }
}

fn header_i64(name: &str, value: i64) {
    web::add_header(name, value.to_string());
}

fn note_runtime(started: Instant) {
    let millis = u128::min(started.elapsed().as_millis(), u128::from(u64::MAX));
    web::add_header("X-Run-Time-ms", millis.to_string());
}
