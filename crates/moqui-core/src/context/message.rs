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

//! Messages and errors for one execution context. Not process-global.

#[derive(Clone, Debug, Default)]
pub struct MessageFacade {
    messages: Vec<String>,
    /// The type of each message: `info`, `success`, `warning` or `danger`, as Java's `MessageInfo`.
    message_types: Vec<String>,
    /// The messages that may be shown on a public site too, each with its type (Java's `addPublic`). They are in
    /// `messages` as well.
    public_messages: Vec<(String, String)>,
    errors: Vec<String>,
    /// For each entry of `errors`, whether it is a fault ([`Self::add_fault`]) rather than a refusal.
    faults: Vec<bool>,
    validation_errors: Vec<ValidationError>,
    error_stack: Vec<SetAside>,
    /// Errors added so far, never taken back, whatever clears or isolates them: see [`Self::errors_added`].
    added: u64,
}

/// The errors [`MessageFacade::push_errors`] set aside until [`MessageFacade::pop_errors`].
#[derive(Clone, Debug, Default)]
struct SetAside {
    errors: Vec<String>,
    faults: Vec<bool>,
    validation_errors: Vec<ValidationError>,
}

/// How many errors a [`MessageFacade`] had, so the ones added after can be taken back out.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct ErrorMark {
    errors: usize,
    validation_errors: usize,
}

/// `ValidationError`: an error for one field of a form or service. Its text is also in the error list, so whatever
/// asks whether there are errors sees it, as Java's `hasError` counts validation errors.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct ValidationError {
    pub form: String,
    pub field: String,
    pub service: String,
    pub message: String,
}

impl ValidationError {
    /// Java's `ValidationError.toStringPretty`: the message, then `(`, then `for field`, ` on form` and ` of service`
    /// with the pretty names that are not empty. As in Java there is no space before the `(` and no closing `)`.
    pub fn to_string_pretty(&self) -> String {
        let pretty = moqui_lib::string::camel_case_to_pretty;
        let mut text = self.message.clone();
        text.push('(');
        let field = pretty(&self.field);
        if !field.is_empty() {
            text.push_str("for field ");
            text.push_str(&field);
        }
        let form = pretty(&self.form);
        if !form.is_empty() {
            text.push_str(" on form ");
            text.push_str(&form);
        }
        let service = pretty(&self.service);
        if !service.is_empty() {
            text.push_str(" of service ");
            text.push_str(&service);
        }
        text
    }
}

impl MessageFacade {
    pub fn new() -> Self {
        Self::default()
    }

    pub fn add_message(&mut self, message: impl Into<String>) {
        self.add_message_typed(message, "info");
    }

    /// A message with its type, `info` when blank.
    pub fn add_message_typed(&mut self, message: impl Into<String>, kind: &str) {
        let message = message.into();
        if message.is_empty() {
            return;
        }
        // A message can show the user a secret once (a new ingest key's token); the log keeps it masked.
        tracing::info!("{}", crate::telemetry::redact_text(&message));
        self.messages.push(message);
        self.message_types
            .push(if kind.trim().is_empty() { "info" } else { kind.trim() }.to_string());
    }

    /// Java's `addPublic`: a message for internal users that a public site or portal may show too.
    pub fn add_public(&mut self, message: impl Into<String>, kind: &str) {
        let message = message.into();
        if message.is_empty() {
            return;
        }
        let kind = if kind.trim().is_empty() { "info" } else { kind.trim() };
        self.public_messages.push((message.clone(), kind.to_string()));
        self.add_message_typed(message, kind);
    }

    /// The public messages, each with its type.
    pub fn public_messages(&self) -> &[(String, String)] {
        &self.public_messages
    }

    /// The type of the message at `index`.
    pub fn message_type(&self, index: usize) -> &str {
        self.message_types.get(index).map_or("info", String::as_str)
    }

    /// A refusal: what a service or script decided the request may not do (`ec.message.addError`). A web answer with
    /// only refusals is a 400 ([`Self::has_fault`]).
    pub fn add_error(&mut self, error: impl Into<String>) {
        self.push_error(error.into(), false);
    }

    /// A fault: the work failed (an exception, a panic, a database error, a timeout) rather than being refused, so the
    /// same request may go another time. A service whose body fails adds its error this way; a web answer with one is a
    /// 500, which clients retry.
    pub fn add_fault(&mut self, error: impl Into<String>) {
        self.push_error(error.into(), true);
    }

    fn push_error(&mut self, error: String, fault: bool) {
        if error.is_empty() {
            return;
        }
        tracing::error!("{error}");
        self.errors.push(error);
        self.faults.push(fault);
        self.added += 1;
    }

    /// Whether any error now held is a fault ([`Self::add_fault`]), not a refusal.
    pub fn has_fault(&self) -> bool {
        self.faults.contains(&true)
    }

    /// An error a call failed with, by its `kind`: a refusal ([`Self::add_error`]) when the kind says the request was
    /// refused ([`is_refusal_kind`]), a fault ([`Self::add_fault`]) otherwise. For an error a caller caught and records:
    /// a database error, a timeout or an I/O failure stays a fault, so a client tries the request again (MD5-5).
    pub fn add_failure(&mut self, error: impl Into<String>, kind: super::ErrorKind) {
        self.push_error(error.into(), !is_refusal_kind(kind));
    }

    /// [`Self::add_failure`] of a caught error: its text for the client ([`super::client_text`], no script stack or
    /// source location), by the kind of the first framework error in its chain.
    pub fn add_caught(&mut self, error: &(dyn std::error::Error + 'static)) {
        self.add_failure(super::client_text(&error.to_string()), super::ErrorKind::of(error));
    }

    /// The errors added since `mark` when there are some and every one is a refusal, else `None`. A body that throws
    /// on those refusals (`throw new Error(ec.message.errorsString)`) refuses too, and a rollback-only transaction after
    /// them is theirs (MD5-5).
    pub fn refusals_since(&self, mark: ErrorMark) -> Option<&[String]> {
        let added = self.faults.get(mark.errors..).filter(|added| !added.is_empty())?;
        if added.contains(&true) {
            return None;
        }
        self.errors.get(mark.errors..)
    }

    /// For each of [`Self::errors`], whether it is a fault, so a caller that puts errors back can keep the mark.
    pub fn fault_marks(&self) -> &[bool] {
        &self.faults
    }

    pub fn add_validation_error(&mut self, form: &str, field: &str, service: &str, message: &str) {
        if message.is_empty() {
            return;
        }
        let text = message.to_string();
        tracing::error!("{text} (field {field})");
        self.errors.push(text);
        self.faults.push(false);
        self.added += 1;
        self.validation_errors.push(ValidationError {
            form: form.to_string(),
            field: field.to_string(),
            service: service.to_string(),
            message: message.to_string(),
        });
    }

    pub fn validation_errors(&self) -> &[ValidationError] {
        &self.validation_errors
    }

    pub fn messages(&self) -> &[String] {
        &self.messages
    }

    pub fn errors(&self) -> &[String] {
        &self.errors
    }

    /// How many errors and validation errors were ever added. An artifact frame compares it at its pop with its value
    /// at the push, so only the frames an error was added under are marked failed, not those popped after it.
    pub fn errors_added(&self) -> u64 {
        self.added
    }

    /// The lines of Java's `getErrorsString`: the errors, then each validation error as `toStringPretty` writes it.
    /// [`Self::errors`] holds a validation error's message too, so that one is not written twice.
    pub fn errors_text(&self) -> Vec<String> {
        let mut owned: Vec<&str> = self
            .validation_errors
            .iter()
            .map(|error| error.message.as_str())
            .collect();
        let mut lines = Vec::with_capacity(self.errors.len());
        for error in &self.errors {
            match owned.iter().position(|message| *message == error) {
                Some(index) => {
                    owned.swap_remove(index);
                }
                None => lines.push(error.clone()),
            }
        }
        lines.extend(self.validation_errors.iter().map(ValidationError::to_string_pretty));
        lines
    }

    /// [`Self::errors_text`] joined by newlines, as Java's `getErrorsString` (without its newline after the last).
    pub fn errors_string(&self) -> String {
        self.errors_text().join("\n")
    }

    /// Java `clearErrors`: the errors and validation errors, not the messages.
    pub fn clear_errors(&mut self) {
        self.errors.clear();
        self.faults.clear();
        self.validation_errors.clear();
    }

    /// Isolate validation errors without discarding the caller's errors or informational messages.
    pub fn push_errors(&mut self) {
        self.error_stack.push(SetAside {
            errors: std::mem::take(&mut self.errors),
            faults: std::mem::take(&mut self.faults),
            validation_errors: std::mem::take(&mut self.validation_errors),
        });
    }

    pub fn pop_errors(&mut self) {
        if let Some(aside) = self.error_stack.pop() {
            self.errors.extend(aside.errors);
            self.faults.extend(aside.faults);
            self.validation_errors.extend(aside.validation_errors);
        }
    }

    /// Take in what another context's facade holds (its messages, errors and validation errors), after work done in that
    /// context on this one's behalf ([`crate::user::as_system`]). Nothing is logged again.
    pub(crate) fn absorb(&mut self, other: MessageFacade) {
        self.messages.extend(other.messages);
        self.message_types.extend(other.message_types);
        self.public_messages.extend(other.public_messages);
        self.added += other.errors.len() as u64;
        self.errors.extend(other.errors);
        self.faults.extend(other.faults);
        self.validation_errors.extend(other.validation_errors);
    }

    /// A mark for [`Self::take_errors_since`].
    pub fn error_mark(&self) -> ErrorMark {
        ErrorMark {
            errors: self.errors.len(),
            validation_errors: self.validation_errors.len(),
        }
    }

    /// The error texts added since `mark`, left in place.
    pub fn errors_since(&self, mark: ErrorMark) -> Vec<String> {
        self.errors
            .get(mark.errors..)
            .map(<[String]>::to_vec)
            .unwrap_or_default()
    }

    /// Removes the errors and validation errors added since `mark` and returns the error texts. The earlier ones stay.
    pub fn take_errors_since(&mut self, mark: ErrorMark) -> Vec<String> {
        self.validation_errors.truncate(mark.validation_errors);
        self.faults.truncate(mark.errors);
        self.errors.split_off(mark.errors.min(self.errors.len()))
    }

    pub fn clear(&mut self) {
        self.messages.clear();
        self.message_types.clear();
        self.public_messages.clear();
        self.errors.clear();
        self.faults.clear();
        self.validation_errors.clear();
    }
}

/// The kinds of error that say the request was refused, not that the work failed: a web answer with only these is a
/// 400 (MD5-5). A rollback-only transaction is not one by itself: its cause decides (`service::call` `record_failure`).
pub fn is_refusal_kind(kind: super::ErrorKind) -> bool {
    use super::ErrorKind;
    matches!(
        kind,
        ErrorKind::Validation
            | ErrorKind::BadRequest
            | ErrorKind::Conflict
            | ErrorKind::Unprocessable
            | ErrorKind::NotFound
            | ErrorKind::MethodNotAllowed
    )
}

#[cfg(test)]
#[path = "message_tests.rs"]
mod tests;
