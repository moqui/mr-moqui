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

//! `ec.message`, the message facade of the entered execution context, as Java's `MessageFacade`: the lists are
//! arrays (`errors`, `messages`, `publicMessages` of texts; `messageInfos` and `publicMessageInfos` of
//! `{message, typeString}`; `validationErrors` of `{form, field, serviceName, message, fieldPretty, ...}`), empty
//! when there is nothing. Each getter has its method form (`getErrors()`), made at the engine's start.

use moqui_lib::object::{Value, ValueMap};

use super::{method, with_ec, Call, HostClass, HostError, Ret};
use crate::context::ErrorClass;

pub(super) static MESSAGE: HostClass = HostClass {
    name: "host:Message",
    methods: &[
        method!("ec.message", "addError", [Text, OptText], None, leaf, add_error),
        method!("ec.message", "addFault", [Text], None, leaf, add_fault),
        method!(
            "ec.message",
            "addValidationError",
            [OptValue, OptValue, OptValue, OptValue],
            None,
            leaf,
            add_validation_error
        ),
        method!(
            "ec.message",
            "addReportError",
            [Text, OptText],
            None,
            leaf,
            add_report_error
        ),
        method!("ec.message", "addMessage", [Text, OptText], None, leaf, add_message),
        method!("ec.message", "addPublic", [Text, OptText], None, leaf, add_public),
        method!("ec.message", "hasError", [], None, leaf, has_error),
        method!("ec.message", "hasFault", [], None, leaf, has_fault),
        method!("ec.message", "isFault", [OptValue], None, leaf, is_fault),
        method!("ec.message", "errorClass", [OptValue], None, leaf, error_class),
        method!("ec.message", "errorMark", [OptText], None, leaf, error_mark),
        method!("ec.message", "errorStatus", [], None, leaf, error_status),
        method!("ec.message", "clearErrors", [], None, leaf, clear_errors),
        method!("ec.message", "clearAll", [], None, leaf, clear_all),
        method!("ec.message", "pushErrors", [], None, leaf, push_errors),
        method!("ec.message", "popErrors", [], None, leaf, pop_errors),
        method!("ec.message", "getErrorsString", [], None, leaf, errors_string),
    ],
    getters: &[
        method!("ec.message", "errorsString", [], None, leaf, errors_string),
        method!("ec.message", "errors", [], None, leaf, errors),
        method!("ec.message", "messages", [], None, leaf, messages),
        method!("ec.message", "messagesString", [], None, leaf, messages_string),
        method!("ec.message", "messageInfos", [], None, leaf, message_infos),
        method!("ec.message", "publicMessages", [], None, leaf, public_messages),
        method!("ec.message", "publicMessageInfos", [], None, leaf, public_message_infos),
        method!("ec.message", "validationErrors", [], None, leaf, validation_errors),
    ],
    hidden: &[],
    shim_js: None,
    shim_members: &[],
};

/// `addError(message, errorClass)`: a refusal, or an error of the class named (`fault`, `authenticationRequired`,
/// `unauthorized`, as [`error_class`] gives it), so a script that records what it caught keeps its class (MD5-5).
fn add_error(call: &mut Call<'_>) -> Result<Ret, HostError> {
    let message = call.text(0).unwrap_or_default().to_string();
    let class = match call.opt_text(1).filter(|name| !name.is_empty()) {
        None => ErrorClass::Refusal,
        Some(name) => class_named(&name).unwrap_or_else(|| {
            tracing::warn!("ec.message.addError: no error class {name}; added as a refusal");
            ErrorClass::Refusal
        }),
    };
    with_ec(|ec| ec.message().add_classed(message, class))?;
    Ok(Ret::Undefined)
}

/// A fault, not a refusal: the work failed (a caught exception, a remote that did not answer), so a web answer is a
/// 500 that a client tries again (MD5-5).
fn add_fault(call: &mut Call<'_>) -> Result<Ret, HostError> {
    let message = call.text(0).unwrap_or_default().to_string();
    with_ec(|ec| ec.message().add_fault(message))?;
    Ok(Ret::Undefined)
}

/// `addValidationError(form, field, serviceName, message, throwable)`.
fn add_validation_error(call: &mut Call<'_>) -> Result<Ret, HostError> {
    let (form, field, service, message) = (
        call.text_or_empty(0),
        call.text_or_empty(1),
        call.text_or_empty(2),
        call.text_or_empty(3),
    );
    with_ec(|ec| ec.message().add_validation_error(&form, &field, &service, &message))?;
    Ok(Ret::Undefined)
}

/// `addReportError(message, field)`: a validation error a screen adds on purpose for a value of its request it could
/// not read, whose widgets are safe to show with it (`MessageFacade::add_report_error`).
fn add_report_error(call: &mut Call<'_>) -> Result<Ret, HostError> {
    let message = call.text(0).unwrap_or_default().to_string();
    let field = call.opt_text(1).unwrap_or_default().to_string();
    with_ec(|ec| ec.message().add_report_error("", &field, &message))?;
    Ok(Ret::Undefined)
}

/// `addMessage(message, type)`: `info`, `success`, `warning` or `danger`.
fn add_message(call: &mut Call<'_>) -> Result<Ret, HostError> {
    let message = call.text(0).unwrap_or_default().to_string();
    let kind = call.text(1).unwrap_or_default().to_string();
    with_ec(|ec| ec.message().add_message_typed(message, &kind))?;
    Ok(Ret::Undefined)
}

/// `addPublic(message, type)`: a message a public site may show too; it is among the messages as well.
fn add_public(call: &mut Call<'_>) -> Result<Ret, HostError> {
    let message = call.text(0).unwrap_or_default().to_string();
    let kind = call.text(1).unwrap_or_default().to_string();
    with_ec(|ec| ec.message().add_public(message, &kind))?;
    Ok(Ret::Undefined)
}

/// Java's `clearAll`: the errors, the messages and the public messages.
fn clear_all(_: &mut Call<'_>) -> Result<Ret, HostError> {
    with_ec(|ec| ec.message().clear())?;
    Ok(Ret::Undefined)
}

fn has_error(_: &mut Call<'_>) -> Result<Ret, HostError> {
    Ok(with_ec(|ec| !ec.message().errors().is_empty())?.into())
}

fn has_fault(_: &mut Call<'_>) -> Result<Ret, HostError> {
    Ok(with_ec(|ec| ec.message().has_fault())?.into())
}

/// An error class by its name (`refusal`, `fault`, `authenticationRequired`, `unauthorized`), or by a kind's as
/// `moquiErrorKind` and [`error_mark`] write it (`Unauthorized`, `AuthenticationRequired`, `Conflict`, `Unavailable`...).
fn class_named(name: &str) -> Option<ErrorClass> {
    ErrorClass::from_name(name).or_else(|| crate::script::runtime::carried_kind(name).map(ErrorClass::of))
}

/// The class of a caught error (MD5-5): by its `moquiErrorKind` when it carries a kind, a fault kind winning over the
/// refusal mark as the engine reads a thrown error (`oxide/errors.rs`); else a refusal for the mark `moquiRefusal`; else
/// a fault (any other throw, or a value that is not an error).
fn class_of(error: &Value) -> ErrorClass {
    let Value::Map(error) = error else {
        return ErrorClass::Fault;
    };
    let text = |name: &str| {
        error
            .get(name)
            .map(moqui_lib::object::to_plain_string)
            .unwrap_or_default()
    };
    if let Some(kind) = crate::script::runtime::carried_kind(&text(crate::script::runtime::KIND_PROPERTY)) {
        return ErrorClass::of(kind);
    }
    if text(crate::script::runtime::REFUSAL_PROPERTY) == "true" {
        return ErrorClass::Refusal;
    }
    ErrorClass::Fault
}

/// `isFault(error)`: whether a caught error is a fault (a database error, a timeout), not a refusal of any class.
fn is_fault(call: &mut Call<'_>) -> Result<Ret, HostError> {
    Ok((class_of(&call.value_or_null(0)) == ErrorClass::Fault).into())
}

/// `errorClass(error)`: the class of a caught error, or with no argument of the errors now held (the one that decides
/// their answer, null with none): `refusal`, `fault`, `authenticationRequired` or `unauthorized` (MD5-5).
fn error_class(call: &mut Call<'_>) -> Result<Ret, HostError> {
    let class = match call.value(0) {
        Some(Value::Null) | None => with_ec(|ec| ec.message().class_since(crate::context::ErrorMark::default()))?,
        Some(error) => Some(class_of(error)),
    };
    Ok(Ret::Value(
        class.map_or(Value::Null, |class| Value::string(class.name())),
    ))
}

/// `errorMark(errorClass)`: the marks for an error a script throws of that class, or of the errors now held, so a helper
/// that clears the errors before its throw keeps them a refusal: `{moquiRefusal: true}` for refusals (no kind of its own,
/// so a catch that maps a refusal by its reason code still does), nothing for a fault. A sign-in or an authorization
/// refusal carries its kind as well (`moquiErrorKind`), so it is still a 401 or a 403; it is not taken for the
/// framework's authorization failure, which only the framework's `moquiDenied` marks (MD5-5). Errors a throw restates
/// while they are still held keep their class. `throw Object.assign(new Error(ec.message.errorsString),
/// ec.message.errorMark())`.
fn error_mark(call: &mut Call<'_>) -> Result<Ret, HostError> {
    let class = match call.opt_text(0).filter(|name| !name.is_empty()) {
        Some(name) => class_named(&name),
        None => with_ec(|ec| ec.message().class_since(crate::context::ErrorMark::default()))?,
    };
    let mut mark = moqui_lib::object::ValueMap::default();
    if let Some(class) = class.filter(|class| *class != ErrorClass::Fault) {
        mark.insert(crate::script::runtime::REFUSAL_PROPERTY.to_string(), Value::Bool(true));
        if matches!(class, ErrorClass::AuthenticationRequired | ErrorClass::Unauthorized) {
            if let Some(kind) = crate::script::host::carried_kind_name(class.kind()) {
                mark.insert(crate::script::runtime::KIND_PROPERTY.to_string(), Value::string(kind));
            }
        }
    }
    Ok(Ret::Value(Value::Map(mark)))
}

/// `errorStatus()`: the status a web answer with the errors now held gets (`web::error_status`: 400 a refusal, 401, 403,
/// 500 a fault), 200 with none.
fn error_status(_: &mut Call<'_>) -> Result<Ret, HostError> {
    let class = with_ec(|ec| ec.message().class_since(crate::context::ErrorMark::default()))?;
    Ok(Ret::Value(Value::I64(i64::from(class.map_or(200, ErrorClass::status)))))
}

fn clear_errors(_: &mut Call<'_>) -> Result<Ret, HostError> {
    with_ec(|ec| ec.message().clear_errors())?;
    Ok(Ret::Undefined)
}

fn push_errors(_: &mut Call<'_>) -> Result<Ret, HostError> {
    with_ec(|ec| ec.message().push_errors())?;
    Ok(Ret::Undefined)
}

fn pop_errors(_: &mut Call<'_>) -> Result<Ret, HostError> {
    with_ec(|ec| ec.message().pop_errors())?;
    Ok(Ret::Undefined)
}

fn errors_string(_: &mut Call<'_>) -> Result<Ret, HostError> {
    Ok(with_ec(|ec| ec.message().errors_string())?.into())
}

/// Java's `getErrors()`: the error texts, a validation error's message among them.
fn errors(_: &mut Call<'_>) -> Result<Ret, HostError> {
    Ok(with_ec(|ec| ec.message().errors().to_vec())?.into())
}

fn messages(_: &mut Call<'_>) -> Result<Ret, HostError> {
    Ok(with_ec(|ec| ec.message().messages().to_vec())?.into())
}

/// Java's `getMessagesString()`: each message and a newline.
fn messages_string(_: &mut Call<'_>) -> Result<Ret, HostError> {
    let mut text = String::new();
    for message in with_ec(|ec| ec.message().messages().to_vec())? {
        text.push_str(&message);
        text.push('\n');
    }
    Ok(text.into())
}

fn info(message: String, kind: &str) -> Value {
    let mut row = ValueMap::default();
    row.insert("message".to_string(), Value::String(message));
    row.insert("typeString".to_string(), Value::string(kind));
    Value::Map(row)
}

/// Java's `getMessageInfos()`: the messages as `{message, typeString}`.
fn message_infos(_: &mut Call<'_>) -> Result<Ret, HostError> {
    let rows = with_ec(|ec| {
        let facade = ec.message();
        let mut rows = Vec::with_capacity(facade.messages().len());
        for (index, message) in facade.messages().iter().enumerate() {
            rows.push(info(message.clone(), facade.message_type(index)));
        }
        rows
    })?;
    Ok(Ret::Value(Value::List(rows)))
}

fn public_messages(_: &mut Call<'_>) -> Result<Ret, HostError> {
    let texts: Vec<String> = with_ec(|ec| {
        ec.message()
            .public_messages()
            .iter()
            .map(|(message, _)| message.clone())
            .collect()
    })?;
    Ok(texts.into())
}

fn public_message_infos(_: &mut Call<'_>) -> Result<Ret, HostError> {
    let rows = with_ec(|ec| {
        ec.message()
            .public_messages()
            .iter()
            .map(|(message, kind)| info(message.clone(), kind))
            .collect()
    })?;
    Ok(Ret::Value(Value::List(rows)))
}

/// Java's `getValidationErrors()`: each as a plain object, with the pretty names Java's `ValidationError` gives.
fn validation_errors(_: &mut Call<'_>) -> Result<Ret, HostError> {
    let pretty = moqui_lib::string::camel_case_to_pretty;
    let rows = with_ec(|ec| {
        let mut rows = Vec::new();
        for error in ec.message().validation_errors() {
            let mut row = ValueMap::default();
            for (name, text) in [
                ("form", error.form.clone()),
                ("field", error.field.clone()),
                ("serviceName", error.service.clone()),
                ("message", error.message.clone()),
                ("formPretty", pretty(&error.form)),
                ("fieldPretty", pretty(&error.field)),
                ("serviceNamePretty", pretty(&error.service)),
                ("stringPretty", error.to_string_pretty()),
            ] {
                row.insert(name.to_string(), Value::String(text));
            }
            rows.push(Value::Map(row));
        }
        rows
    })?;
    Ok(Ret::Value(Value::List(rows)))
}
