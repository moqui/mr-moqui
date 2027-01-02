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
    /// For each entry of `errors`, what it is: a refusal, a fault ([`Self::add_fault`]), or a sign-in or authorization
    /// refusal ([`ErrorClass`]).
    classes: Vec<ErrorClass>,
    /// For each entry of `errors`, its place in the order of adds (the value of `added` once it was added), so an error
    /// added after a mark is told from one held before it whatever was cleared between ([`Self::holds_error_added_after`]).
    seqs: Vec<u64>,
    validation_errors: Vec<ValidationError>,
    error_stack: Vec<SetAside>,
    /// Errors added so far, never taken back, whatever clears or isolates them: see [`Self::errors_added`].
    added: u64,
    /// Service calls skipped because an error was held or their input did not validate ([`Self::note_skipped_call`]),
    /// never taken back, whatever clears, sets aside or takes the errors, as [`Self::added`]; only an optional call that
    /// failed takes back its own ([`Self::take_back_skipped_calls`]).
    skipped_calls: u64,
    /// The add order ([`Self::seqs`]) of each error added as a report error ([`Self::add_report_error`]).
    report_seqs: Vec<u64>,
    /// The form (or service), field and rule of each validation error added since the last
    /// [`Self::take_validation_events`], for the `moqui.form.validation` events written when a frame ends; never the
    /// message. Kept whatever clears or sets aside the errors: the user was told each one. At most
    /// [`MAX_VALIDATION_EVENTS`].
    validation_events: Vec<ValidationEvent>,
}

/// At most this many validation events wait for a frame's end ([`MessageFacade::take_validation_events`]).
pub const MAX_VALIDATION_EVENTS: usize = 64;

/// A validation error as a `moqui.form.validation` event has it: the form (or the service), the field and the rule
/// that refused the value, never the value or the message.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct ValidationEvent {
    pub form: String,
    pub field: String,
    pub rule: &'static str,
}

/// The errors [`MessageFacade::push_errors`] set aside until [`MessageFacade::pop_errors`].
#[derive(Clone, Debug, Default)]
struct SetAside {
    errors: Vec<String>,
    classes: Vec<ErrorClass>,
    seqs: Vec<u64>,
    validation_errors: Vec<ValidationError>,
}

/// What an error in the message facade is, for the status of a web answer with it (MD5-5, `web::error_status`).
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum ErrorClass {
    /// The request may not go, and the same request would be refused again: a 400.
    #[default]
    Refusal,
    /// The work failed (an exception, a database error, a timeout), so the request may go another time: a 500.
    Fault,
    /// The request needs a signed-in user: a 401, which a client holds until a sign-in.
    AuthenticationRequired,
    /// The user may not do this: a 403.
    Unauthorized,
}

impl ErrorClass {
    /// The class of an error of `kind`: a refusal for a client kind ([`is_refusal_kind`]), its own for a sign-in or an
    /// authorization refusal, a fault otherwise.
    pub fn of(kind: super::ErrorKind) -> Self {
        match kind {
            super::ErrorKind::AuthenticationRequired => Self::AuthenticationRequired,
            super::ErrorKind::Unauthorized => Self::Unauthorized,
            kind if is_refusal_kind(kind) => Self::Refusal,
            _ => Self::Fault,
        }
    }

    /// The kind an error of this class is thrown or answered with: a Conflict for a refusal, a general error for a
    /// fault, a sign-in or an authorization refusal's own.
    pub fn kind(self) -> super::ErrorKind {
        match self {
            Self::Refusal => super::ErrorKind::Conflict,
            Self::Fault => super::ErrorKind::General,
            Self::AuthenticationRequired => super::ErrorKind::AuthenticationRequired,
            Self::Unauthorized => super::ErrorKind::Unauthorized,
        }
    }

    /// The status of a web answer with errors of this class at worst ([`MessageFacade::class_since`]).
    pub fn status(self) -> u16 {
        match self {
            Self::Refusal => 400,
            Self::Fault => 500,
            Self::AuthenticationRequired => 401,
            Self::Unauthorized => 403,
        }
    }

    /// Its name, as a script and the edge link give it: `refusal`, `fault`, `authenticationRequired`, `unauthorized`.
    pub fn name(self) -> &'static str {
        match self {
            Self::Refusal => "refusal",
            Self::Fault => "fault",
            Self::AuthenticationRequired => "authenticationRequired",
            Self::Unauthorized => "unauthorized",
        }
    }

    /// The class of a [`Self::name`], its case aside (`Fault`, `Unauthorized` as a kind is written), `None` for another text.
    pub fn from_name(name: &str) -> Option<Self> {
        [
            Self::Refusal,
            Self::Fault,
            Self::AuthenticationRequired,
            Self::Unauthorized,
        ]
        .into_iter()
        .find(|class| class.name().eq_ignore_ascii_case(name))
    }

    /// Which of two classes decides an answer: a fault, then a sign-in refusal, then an authorization refusal, then a
    /// refusal.
    pub(crate) fn rank(self) -> u8 {
        match self {
            Self::Fault => 3,
            Self::AuthenticationRequired => 2,
            Self::Unauthorized => 1,
            Self::Refusal => 0,
        }
    }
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
        self.push_error(error.into(), ErrorClass::Refusal);
    }

    /// A fault: the work failed (an exception, a panic, a database error, a timeout) rather than being refused, so the
    /// same request may go another time. A service whose body fails adds its error this way; a web answer with one is a
    /// 500, which clients retry.
    pub fn add_fault(&mut self, error: impl Into<String>) {
        self.push_error(error.into(), ErrorClass::Fault);
    }

    /// An error of the given class.
    pub fn add_classed(&mut self, error: impl Into<String>, class: ErrorClass) {
        self.push_error(error.into(), class);
    }

    /// The error of a login that did not sign in. A refusal writes no line here: the attempt has its own
    /// (`security_events::note_sign_in`). Any other error is logged as [`Self::add_error`] does.
    pub fn add_login_error(&mut self, error: impl Into<String>) {
        let error = error.into();
        if error == crate::user::signin_core::REFUSAL {
            self.keep_error(error, ErrorClass::Refusal);
        } else {
            self.push_error(error, ErrorClass::Refusal);
        }
    }

    fn push_error(&mut self, error: String, class: ErrorClass) {
        if !error.is_empty() {
            tracing::error!("{error}");
        }
        self.keep_error(error, class);
    }

    fn keep_error(&mut self, error: String, class: ErrorClass) {
        if error.is_empty() {
            return;
        }
        self.errors.push(error);
        self.classes.push(class);
        self.added += 1;
        self.seqs.push(self.added);
    }

    /// Whether any error now held is a fault ([`Self::add_fault`]), not a refusal.
    pub fn has_fault(&self) -> bool {
        self.classes.contains(&ErrorClass::Fault)
    }

    /// Whether an error now held is of `class`.
    pub fn has_class(&self, class: ErrorClass) -> bool {
        self.classes.contains(&class)
    }

    /// An error a call failed with, by its `kind` ([`ErrorClass::of`]): a refusal when the kind says the request was
    /// refused, a sign-in or authorization refusal as itself, a fault otherwise. For an error a caller caught and
    /// records: a database error, a timeout or an I/O failure stays a fault, so a client tries the request again (MD5-5).
    pub fn add_failure(&mut self, error: impl Into<String>, kind: super::ErrorKind) {
        self.push_error(error.into(), ErrorClass::of(kind));
    }

    /// [`Self::add_failure`] of a caught error: its text for the client ([`super::client_text`], no script stack or
    /// source location), by the kind of the first framework error in its chain.
    pub fn add_caught(&mut self, error: &(dyn std::error::Error + 'static)) {
        self.add_failure(super::client_text(&error.to_string()), super::ErrorKind::of(error));
    }

    /// The errors added since `mark` when there are some and none is a fault, else `None`. A rollback-only transaction
    /// after them is theirs (MD5-5).
    pub fn refusals_since(&self, mark: ErrorMark) -> Option<&[String]> {
        let added = self.classes.get(mark.errors..).filter(|added| !added.is_empty())?;
        if added.contains(&ErrorClass::Fault) {
            return None;
        }
        self.errors.get(mark.errors..)
    }

    /// Whether `thrown` restates the refusals added since `mark` (there are some and none is a fault): each of them is
    /// a whole line of it, or whole consecutive lines for one of several lines, compared with their whitespace
    /// collapsed, a validation error also as `errorsString` writes it. So `throw new Error(ec.message.errorsString)`
    /// after refusals refuses too, while a later throw of another failure does not, nor does a blank refusal match.
    pub fn restates_refusals_since(&self, mark: ErrorMark, thrown: &str) -> bool {
        let Some(refusals) = self.refusals_since(mark) else {
            return false;
        };
        let lines: Vec<String> = thrown.lines().map(normalized_line).collect();
        let validation = self.validation_errors.get(mark.validation_errors..).unwrap_or_default();
        refusals.iter().all(|refusal| {
            let mut forms = vec![refusal.clone()];
            forms.extend(
                validation
                    .iter()
                    .filter(|error| &error.message == refusal)
                    .map(ValidationError::to_string_pretty),
            );
            forms.iter().any(|form| holds_lines(&lines, form))
        })
    }

    /// Whether `thrown` [restates the refusals added since `mark`](Self::restates_refusals_since) and says nothing more:
    /// each of its lines is a line of theirs. Recorded too, it would show the user the same words twice.
    pub fn only_restates_since(&self, mark: ErrorMark, thrown: &str) -> bool {
        if !self.restates_refusals_since(mark, thrown) {
            return false;
        }
        let refusals = self.errors.get(mark.errors..).unwrap_or_default();
        let validation = self.validation_errors.get(mark.validation_errors..).unwrap_or_default();
        let forms = validation.iter().map(ValidationError::to_string_pretty);
        let said: Vec<String> = refusals
            .iter()
            .cloned()
            .chain(forms)
            .flat_map(|form| form.lines().map(normalized_line).collect::<Vec<_>>())
            .collect();
        thrown
            .lines()
            .map(normalized_line)
            .filter(|line| !line.is_empty())
            .all(|line| said.contains(&line))
    }

    /// The kind that stands for the errors added since `mark` taken as one error, so a caller that records it again
    /// records it as they were: a general error (a fault) with a fault among them, else a sign-in or an authorization
    /// refusal's kind with one, else a Conflict (a refusal); `None` with none.
    pub fn kind_since(&self, mark: ErrorMark) -> Option<super::ErrorKind> {
        self.class_since(mark).map(ErrorClass::kind)
    }

    /// The class that decides the errors added since `mark` (a fault, then a sign-in refusal, then an authorization
    /// refusal, then a refusal), `None` with none; since `ErrorMark::default()`, of all the errors held.
    pub fn class_since(&self, mark: ErrorMark) -> Option<ErrorClass> {
        self.classes
            .get(mark.errors..)?
            .iter()
            .copied()
            .max_by_key(|class| class.rank())
    }

    /// For each of [`Self::errors`], its class, so a caller that puts errors back can keep it.
    pub fn classes(&self) -> &[ErrorClass] {
        &self.classes
    }

    /// The errors added since `mark`, each with its class.
    pub fn classed_since(&self, mark: ErrorMark) -> impl Iterator<Item = (&str, ErrorClass)> {
        let errors = self.errors.get(mark.errors..).unwrap_or_default();
        let classes = self.classes.get(mark.errors..).unwrap_or_default();
        errors.iter().map(String::as_str).zip(classes.iter().copied())
    }

    pub fn add_validation_error(&mut self, form: &str, field: &str, service: &str, message: &str) {
        self.add_validation_error_rule(form, field, service, "custom", message);
    }

    /// [`Self::add_validation_error`] with the rule that refused the value (`required`, `type`, `html`, or a check's
    /// element name such as `matches` or `text-length`; `custom` for one a screen or script adds), for the
    /// `moqui.form.validation` event ([`Self::take_validation_events`]).
    pub fn add_validation_error_rule(
        &mut self,
        form: &str,
        field: &str,
        service: &str,
        rule: &'static str,
        message: &str,
    ) {
        if message.is_empty() {
            return;
        }
        if self.validation_events.len() < MAX_VALIDATION_EVENTS {
            self.validation_events.push(ValidationEvent {
                form: if form.is_empty() { service } else { form }.to_string(),
                field: field.to_string(),
                rule,
            });
        }
        let text = message.to_string();
        tracing::error!("{text} (field {field})");
        self.errors.push(text);
        self.classes.push(ErrorClass::Refusal);
        self.added += 1;
        self.seqs.push(self.added);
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

    /// The validation events added since the last take ([`Self::add_validation_error_rule`]), taken.
    pub fn take_validation_events(&mut self) -> Vec<ValidationEvent> {
        std::mem::take(&mut self.validation_events)
    }

    /// Whether a validation event waits to be taken.
    pub fn has_validation_events(&self) -> bool {
        !self.validation_events.is_empty()
    }

    /// A report error: a validation error a screen adds on purpose for a value of its own request it could not read (a
    /// find field's date, BOSS's `FindDates.reportInvalid`), knowing that what it shows does not depend on that value
    /// being right. It is a validation error in every other respect (`hasError`, the field, the box); only when each
    /// error held is one may the screen keep its widgets below them ([`Self::only_report_errors`]).
    pub fn add_report_error(&mut self, form: &str, field: &str, message: &str) {
        if message.is_empty() {
            return;
        }
        self.add_validation_error(form, field, "", message);
        self.report_seqs.push(self.added);
    }

    /// Whether errors are held and each is a report error ([`Self::add_report_error`]), so a screen may still show its
    /// widgets with them (when no service call was skipped either: [`Self::skipped_calls`]). Any other error, a
    /// validation error a find or a service's parameters added included, replaces them.
    pub fn only_report_errors(&self) -> bool {
        !self.errors.is_empty() && self.seqs.iter().all(|seq| self.report_seqs.contains(seq))
    }

    /// A service call was skipped, returning no results, because an error was held or its input did not validate
    /// (`service::call`).
    pub fn note_skipped_call(&mut self) {
        self.skipped_calls += 1;
    }

    /// How many service calls were ever skipped ([`Self::note_skipped_call`]): a skipped call returned no results, and a
    /// guard service (an access check whose answer hides data) among them would let a screen's widgets show what it
    /// hides. No clear, set-aside or take of the errors takes it back; only an optional call that failed takes back the
    /// skips made under it ([`Self::take_back_skipped_calls`]).
    pub fn skipped_calls(&self) -> u64 {
        self.skipped_calls
    }

    /// The skips counted since `count`, a value of [`Self::skipped_calls`], taken back: for an optional call that
    /// failed (`service::optional`), which gives its caller none of its results, so a call skipped under it hid nothing
    /// the caller shows. Its caller learns of the failure from the call's answer instead.
    pub(crate) fn take_back_skipped_calls(&mut self, count: u64) {
        self.skipped_calls = self.skipped_calls.min(count);
    }

    /// The errors held that were added after `added`, a value of [`Self::errors_added`], with the highest such value:
    /// what a box that showed the errors up to `added` has not shown, whatever was cleared between.
    pub fn errors_added_after(&self, added: u64) -> (Vec<String>, u64) {
        let texts = self
            .errors
            .iter()
            .zip(&self.seqs)
            .filter(|(_, seq)| **seq > added)
            .map(|(text, _)| text.clone())
            .collect();
        (texts, self.seqs.iter().copied().max().unwrap_or(0).max(added))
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
        self.classes.clear();
        self.seqs.clear();
        self.validation_errors.clear();
    }

    /// Isolate validation errors without discarding the caller's errors or informational messages.
    pub fn push_errors(&mut self) {
        self.error_stack.push(SetAside {
            errors: std::mem::take(&mut self.errors),
            classes: std::mem::take(&mut self.classes),
            seqs: std::mem::take(&mut self.seqs),
            validation_errors: std::mem::take(&mut self.validation_errors),
        });
    }

    pub fn pop_errors(&mut self) {
        if let Some(aside) = self.error_stack.pop() {
            self.errors.extend(aside.errors);
            self.classes.extend(aside.classes);
            self.seqs.extend(aside.seqs);
            self.validation_errors.extend(aside.validation_errors);
        }
    }

    /// Take in what another context's facade holds (its messages, errors and validation errors), after work done in that
    /// context on this one's behalf ([`crate::user::as_system`]). Nothing is logged again.
    pub(crate) fn absorb(&mut self, other: MessageFacade) {
        self.messages.extend(other.messages);
        self.message_types.extend(other.message_types);
        self.public_messages.extend(other.public_messages);
        for _ in &other.errors {
            self.added += 1;
            self.seqs.push(self.added);
        }
        self.errors.extend(other.errors);
        self.classes.extend(other.classes);
        self.validation_errors.extend(other.validation_errors);
    }

    /// A mark for [`Self::take_errors_since`].
    pub fn error_mark(&self) -> ErrorMark {
        ErrorMark {
            errors: self.errors.len(),
            validation_errors: self.validation_errors.len(),
        }
    }

    /// Whether an error now held was added after `added`, a value of [`Self::errors_added`]: a clear between does not
    /// hide it (an error held before the mark, then cleared, then another added: the count of the held errors may be
    /// what it was), and an error held before the mark that a pop put back is not one.
    pub fn holds_error_added_after(&self, added: u64) -> bool {
        self.seqs.iter().any(|seq| *seq > added)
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
        self.classes.truncate(mark.errors);
        self.seqs.truncate(mark.errors);
        self.errors.split_off(mark.errors.min(self.errors.len()))
    }

    pub fn clear(&mut self) {
        self.messages.clear();
        self.message_types.clear();
        self.public_messages.clear();
        self.errors.clear();
        self.classes.clear();
        self.seqs.clear();
        self.validation_errors.clear();
    }
}

/// A line of a thrown text, compared: its whitespace collapsed, and a leading `Error: ` (a script's throw) left out.
fn normalized_line(line: &str) -> String {
    let collapsed = line.split_whitespace().collect::<Vec<_>>().join(" ");
    crate::service::optional::thrown_words(&collapsed).to_string()
}

/// Whether `text`'s lines, normalized, are whole consecutive lines of `lines`. A blank text holds nowhere.
fn holds_lines(lines: &[String], text: &str) -> bool {
    let wanted: Vec<String> = text
        .lines()
        .map(normalized_line)
        .filter(|line| !line.is_empty())
        .collect();
    !wanted.is_empty() && lines.windows(wanted.len()).any(|window| window == wanted.as_slice())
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
