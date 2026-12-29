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

//! The optional call: a read a page can do without (Big-Reviews1 4.6, plans/archive/big-reviews1/Framework.md A2-1). It runs in
//! a transaction of its own; when it refuses or fails its errors are taken back, its caller gets none of its results and
//! goes on, and the answer says what kind of failure it was: a refusal, a sign-in or an authorization refusal, a fault,
//! or a call not run because errors stood before it. `<service-call optional="true" failure-field="...">` and
//! `ec.service.sync()...optional().call()` share it.

use std::collections::BTreeMap;

use moqui_lib::object::Value;

use super::call::CallOptions;
use crate::context::{Error, ErrorClass, ErrorKind, ErrorMark, ExecutionContext, MessageFacade};

/// What kind of failure an optional call had.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum FailureKind {
    /// The service refused (validation included), or threw a coded text (`RECORD_UNAVAILABLE: ...`).
    Refusal,
    /// The service or the framework refused the user: an authorization refusal.
    Unauthorized,
    /// The service needs a signed-in user.
    AuthenticationRequired,
    /// The work failed: an exception, a database error, a timeout.
    Fault,
    /// Errors stood before the call, so it did not run (a service does not run while the request has an error).
    Skipped,
}

impl FailureKind {
    /// Its name, as a script reads it: `refusal`, `unauthorized`, `authenticationRequired`, `fault`, `skipped`.
    pub fn name(self) -> &'static str {
        match self {
            Self::Refusal => "refusal",
            Self::Unauthorized => "unauthorized",
            Self::AuthenticationRequired => "authenticationRequired",
            Self::Fault => "fault",
            Self::Skipped => "skipped",
        }
    }

    fn of(class: ErrorClass) -> Self {
        match class {
            ErrorClass::Refusal => Self::Refusal,
            ErrorClass::Unauthorized => Self::Unauthorized,
            ErrorClass::AuthenticationRequired => Self::AuthenticationRequired,
            ErrorClass::Fault => Self::Fault,
        }
    }
}

/// Why an optional call gave no results.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Failure {
    pub kind: FailureKind,
    /// A refusal's code, its `CODE: ` prefix (`RECORD_UNAVAILABLE`).
    pub code: Option<String>,
    /// Text a page may show: a refusal's own words (at most [`REASON_CHARS`] characters), a fixed sentence for an
    /// authorization refusal and a fault, none for a call skipped.
    pub reason: Option<String>,
}

impl Failure {
    /// `{kind, code, reason}`, as a script reads it.
    pub fn to_value(&self) -> Value {
        let text = |value: &Option<String>| value.as_deref().map_or(Value::Null, Value::string);
        let mut map = moqui_lib::object::ValueMap::default();
        map.insert("kind".into(), Value::string(self.kind.name()));
        map.insert("code".into(), text(&self.code));
        map.insert("reason".into(), text(&self.reason));
        Value::Map(map)
    }
}

/// What an optional call answers: its results when it worked, else why not. Never both.
#[derive(Clone, Debug, Default)]
pub struct Outcome {
    pub out: Option<BTreeMap<String, Value>>,
    pub failure: Option<Failure>,
}

impl Outcome {
    /// `{out, failure}`, as a script reads it.
    pub fn to_value(&self) -> Value {
        let mut map = moqui_lib::object::ValueMap::default();
        let out = self
            .out
            .as_ref()
            .map_or(Value::Null, |out| Value::Map(out.clone().into_iter().collect()));
        map.insert("out".into(), out);
        map.insert(
            "failure".into(),
            self.failure.as_ref().map_or(Value::Null, Failure::to_value),
        );
        Value::Map(map)
    }
}

/// The longest refusal text given as a reason; a longer one is cut there.
pub const REASON_CHARS: usize = 300;

/// The codes without an underscore that the services refuse with (`FAILED: ...`); any other code has one
/// (`RECORD_UNAVAILABLE`). An exception's own prefix (a database's `ERROR: `, `SQL: `, `URL: `, `JSON: `) is never a code.
/// Moved from `AdminCalls.js` `reasonOf`, which keeps a copy for its `read` (Q15).
const SINGLE_WORD_CODES: [&str; 30] = [
    "ACTIVE",
    "CANCELLED",
    "CLOSED",
    "COMPLETED",
    "CONFLICT",
    "EMPTY",
    "EXPIRED",
    "FAILED",
    "FORBIDDEN",
    "GUEST",
    "INCOMPLETE",
    "NONADDITIVE",
    "ORGANIZATION",
    "OUTSTANDING",
    "OVERDUE",
    "OVERLAP",
    "PENDING",
    "PRINTED",
    "PURGED",
    "REFUSED",
    "REVIEW",
    "SELF",
    "SETTLED",
    "SHORTAGE",
    "SHORTFALL",
    "UNBALANCED",
    "UNCONFIRMED",
    "UNPACKAGED",
    "WAITLISTED",
    "WITHDRAWN",
];

/// Run `name` as an optional call. With errors standing it does not run, they stay, and the failure is
/// [`FailureKind::Skipped`]. Otherwise it runs in a new transaction (one a declared `transaction="ignore"` suspends
/// the caller's for), and when it left errors, threw, or was refused by the framework's authorization, its errors and
/// the skips counted under it are taken back and the caller gets no results. Its fault adds one warning message to the
/// request, whatever the number of optional calls that failed.
///
/// Never a multi call: a multi call's rows run in the caller's transaction, which a failing row marks for rollback, so
/// the XML actions and the builder refuse one, and a multi option here runs as one call.
pub fn call(name: &str, parameters: BTreeMap<String, Value>, options: &CallOptions) -> Outcome {
    let mut options = options.clone();
    options.multi = false;
    options.require_new_transaction = Some(true);
    // errors stood before it or not: it neither sets them aside nor throws its own
    options.ignore_previous_error = false;
    options.throw_on_error = false;
    let before = ExecutionContext::with_current(|ctx| {
        let messages = ctx.message();
        (
            messages.error_mark(),
            messages.skipped_calls(),
            !messages.errors().is_empty(),
        )
    });
    if let Some((_, _, true)) = before {
        tracing::warn!(service = %name, "Found error(s) before service {name}, so not running optional service");
        ExecutionContext::with_current(|ctx| ctx.message().note_skipped_call());
        return Outcome {
            out: None,
            failure: Some(Failure {
                kind: FailureKind::Skipped,
                code: None,
                reason: None,
            }),
        };
    }
    let called = super::call::sync_with_owned(name, parameters, &options);
    let Some((mark, skipped, _)) = before else {
        // no execution context, so no errors were recorded either: only what was thrown tells
        return match called {
            Ok(out) => Outcome {
                out: Some(out),
                failure: None,
            },
            Err(err) => {
                let (kind, text) = thrown_kind(&err);
                Outcome {
                    out: None,
                    failure: Some(failure_of(kind, &text)),
                }
            }
        };
    };
    // what failed is read and taken back under the message facade's borrow; the failure's text is made after it, as a
    // localized sentence reads the database
    let told = ExecutionContext::with_current(|ctx| {
        let mut messages = ctx.message();
        let recorded = !messages.errors_since(mark).is_empty();
        let told = match &called {
            Ok(_) if !recorded => return None,
            // the framework's authorization refusal, which passes an ignore-error, or another error the call gave back
            // rather than recorded
            Err(err) if err.denied().is_some() || !recorded => thrown_kind(err),
            _ => recorded_kind(&messages, mark),
        };
        messages.take_errors_since(mark);
        messages.take_back_skipped_calls(skipped);
        Some(told)
    })
    .flatten();
    let failure = told.map(|(kind, text)| failure_of(kind, &text));
    if let Some(Failure {
        kind: FailureKind::Fault,
        reason: Some(reason),
        ..
    }) = &failure
    {
        ExecutionContext::with_current(|ctx| {
            let mut messages = ctx.message();
            if !messages.messages().contains(reason) {
                messages.add_message_typed(reason.clone(), "warning");
            }
        });
    }
    match failure {
        None => Outcome {
            out: called.ok(),
            failure: None,
        },
        Some(failure) => {
            if failure.kind == FailureKind::Fault {
                if let Err(err) = &called {
                    tracing::error!(service = %name, "Optional service {name} failed: {}", err.diagnostic());
                }
            } else {
                tracing::info!(service = %name, kind = failure.kind.name(), "Optional service {name} gave no results: {}",
                    failure.reason.as_deref().unwrap_or_default());
            }
            Outcome {
                out: None,
                failure: Some(failure),
            }
        }
    }
}

/// The kind of failure the errors recorded since `mark` tell (there are some), and the text of the first of that kind.
/// A fault whose text is coded, as a plain `throw new Error('RECORD_UNAVAILABLE: ...')` is recorded, counts as a refusal
/// here, for the optional call only (Q15).
fn recorded_kind(messages: &MessageFacade, mark: ErrorMark) -> (FailureKind, String) {
    let classed: Vec<(&str, ErrorClass)> = messages
        .classed_since(mark)
        .map(|(text, class)| match class {
            ErrorClass::Fault if coded_start(text).is_some() => (text, ErrorClass::Refusal),
            class => (text, class),
        })
        .collect();
    let class = classed
        .iter()
        .map(|(_, class)| *class)
        .max_by_key(|class| class.rank())
        .unwrap_or(ErrorClass::Fault);
    let kind = FailureKind::of(class);
    let first = classed.iter().find(|(_, other)| *other == class).map(|(text, _)| *text);
    (kind, first.unwrap_or_default().to_string())
}

/// The kind of failure of an error the call gave back, and its text: the framework's authorization refusal is one, any
/// other by its kind, a coded text a refusal.
fn thrown_kind(err: &Error) -> (FailureKind, String) {
    let text = crate::context::client_text(err.message());
    let kind = if err.denied().is_some() {
        FailureKind::Unauthorized
    } else if coded_start(&text).is_some()
        && !matches!(err.kind(), ErrorKind::AuthenticationRequired | ErrorKind::Unauthorized)
    {
        FailureKind::Refusal
    } else {
        FailureKind::of(ErrorClass::of(err.kind()))
    };
    (kind, text)
}

fn failure_of(kind: FailureKind, text: &str) -> Failure {
    let fixed = |sentence: &str| Some(crate::l10n::localize(sentence).unwrap_or_else(|_| sentence.to_string()));
    match kind {
        FailureKind::Refusal => {
            let (code, words) = match coded(text) {
                Some((code, words)) => (Some(code.to_string()), words),
                None => (None, text.trim()),
            };
            Failure {
                kind,
                code,
                reason: (!words.is_empty()).then(|| words.chars().take(REASON_CHARS).collect()),
            }
        }
        FailureKind::Unauthorized | FailureKind::AuthenticationRequired => Failure {
            kind,
            code: None,
            reason: fixed("This is not available to you"),
        },
        FailureKind::Fault => Failure {
            kind,
            code: None,
            reason: fixed("This part of the page could not be loaded"),
        },
        FailureKind::Skipped => Failure {
            kind,
            code: None,
            reason: None,
        },
    }
}

/// The code a text starts with, after any `Error: ` a script's throw put before it: `RECORD_UNAVAILABLE` of
/// `Error: RECORD_UNAVAILABLE: The record is not available`.
pub fn coded_start(text: &str) -> Option<&str> {
    let (code, after) = thrown_words(text).split_once(": ")?;
    (is_code(code) && !after.trim().is_empty()).then_some(code)
}

/// The code a line starts with and its words: `CODE: words`, also as a script threw it (`Error: CODE: words`) and with the
/// field it is about (`CODE[field]: words`, [`coded_field`]). None for a line without a code, which is a sentence as it stands.
pub fn coded_line(line: &str) -> Option<(&str, &str)> {
    let (head, words) = thrown_words(line).split_once(": ")?;
    let (code, _) = code_and_field(head);
    let words = words.trim_start();
    (is_code(code) && !words.is_empty()).then_some((code, words))
}

/// The field that the code of a [`coded_line`] names: `title` of `VALUE_INVALID[title]: Write a title`.
pub(crate) fn coded_field(line: &str) -> Option<&str> {
    let (head, _) = thrown_words(line).split_once(": ")?;
    let (code, field) = code_and_field(head);
    field.filter(|_| is_code(code))
}

/// The code before a line's colon and the field in brackets after it.
fn code_and_field(head: &str) -> (&str, Option<&str>) {
    match head.strip_suffix(']').and_then(|head| head.split_once('[')) {
        Some((code, field)) if !field.is_empty() && !field.contains(char::is_whitespace) => (code, Some(field)),
        _ => (head, None),
    }
}

/// `text` without the name a script error's text starts with, once for each script it was thrown through.
pub(crate) fn thrown_words(text: &str) -> &str {
    let mut rest = text.trim_start();
    while let Some(after) = rest.strip_prefix("Error: ") {
        rest = after.trim_start();
    }
    rest
}

/// The first `CODE: words` in a text, anywhere in it, as `AdminCalls.js` `reasonOf` reads one: the code and its
/// words up to the end of the line or a `|`.
pub fn coded(text: &str) -> Option<(&str, &str)> {
    let bytes = text.as_bytes();
    let mut search = 0;
    while let Some(found) = text[search..].find(": ") {
        let colon = search + found;
        search = colon + 2;
        // the code is the run of code characters before the colon, at a word start
        let start = text[..colon]
            .char_indices()
            .rev()
            .take_while(|(_, ch)| ch.is_ascii_uppercase() || ch.is_ascii_digit() || *ch == '_')
            .last()
            .map_or(colon, |(index, _)| index);
        let at_word_start = start == 0 || !(bytes[start - 1].is_ascii_alphanumeric() || bytes[start - 1] == b'_');
        let code = &text[start..colon];
        if !at_word_start || !is_code(code) {
            continue;
        }
        let words = text[search..].split(['\n', '|']).next().unwrap_or_default().trim();
        if !words.is_empty() {
            return Some((code, words));
        }
    }
    None
}

/// The prefixes of a library's or driver's own error codes (SQLite's `SQLITE_BUSY`, MySQL's `ER_LOCK_WAIT_TIMEOUT`, a
/// `ERR_` of Node-style errors), which say the work failed, not that it was refused: never a refusal code.
const LIBRARY_CODE_PREFIXES: [&str; 6] = ["SQLITE_", "ER_", "ERR_", "SQL_", "PG_", "MYSQL_"];

/// A refusal code: an upper-case letter, then two or more upper-case letters, digits or underscores, with an
/// underscore among them, or one of [`SINGLE_WORD_CODES`]; never one of a library's ([`LIBRARY_CODE_PREFIXES`]).
fn is_code(code: &str) -> bool {
    let mut chars = code.chars();
    chars.next().is_some_and(|first| first.is_ascii_uppercase())
        && code.len() >= 3
        && chars.all(|ch| ch.is_ascii_uppercase() || ch.is_ascii_digit() || ch == '_')
        && (code.contains('_') || SINGLE_WORD_CODES.contains(&code))
        && !LIBRARY_CODE_PREFIXES.iter().any(|prefix| code.starts_with(prefix))
}

#[cfg(test)]
#[path = "optional_tests.rs"]
mod tests;
