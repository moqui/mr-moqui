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

//! A refusal in the answer of a page's transition: a person reads its words, so its code comes off the text and goes to
//! a field of its own, `reasonCodes`, for the page's code or another program that acts on it. The `Error: ` of a script's
//! throw comes off too, and a refusal that was thrown on through several services is told once. One that names the field it
//! is about (`CODE[field]: words`) is in `fieldRefusals` too, so the form that has the field shows it there.
//!
//! The services write a refusal as `CODE: words` ([`coded_line`] tells a code from a sentence). Only what is written for
//! a page is changed: `ec.message`, what a script catches, the log, a REST answer and an agent's render keep the text as
//! it is. `run_transition` marks the request as a page's ([`super::note_page_transition`]).

use std::collections::HashMap;

use moqui_lib::object::Value;

use crate::context::ValidationError;
use crate::service::optional::{coded_field, coded_line, thrown_words};

/// The field of a JSON answer with the codes of its refusals, each once.
const REASON_CODES: &str = "reasonCodes";

/// The field of a JSON answer with the refusals whose codes name a field, `{field, message}` each. The `message` is a line of
/// `errors` too, which a client takes out of them where it shows the refusal at the field.
const FIELD_REFUSALS: &str = "fieldRefusals";

/// `text` as a page shows it: each of its lines without the `Error: ` and the refusal code it starts with, and none that
/// was thrown to say again what one before it says.
#[must_use]
pub fn in_words(text: &str) -> String {
    Codes::default().off(text)
}

/// [`in_words`] of the errors of one answer, without those that only say again what the others say.
pub(crate) fn errors_in_words(errors: &[String]) -> Vec<String> {
    let (mut codes, mut lines) = (Codes::default(), Lines::default());
    errors
        .iter()
        .filter_map(|text| codes.off_error(text, &mut lines))
        .collect()
}

/// [`errors_in_words`], with the lines whose codes name a field apart, as validation errors of no form.
pub(crate) fn errors_by_field(errors: &[String]) -> (Vec<String>, Vec<ValidationError>) {
    let (mut codes, mut lines) = (Codes::default(), Lines::default());
    let mut rest = Vec::new();
    let mut of_fields = Vec::new();
    for error in errors {
        let from = lines.kept.len();
        let Some(words) = codes.off_error(error, &mut lines) else {
            continue;
        };
        let refused = lines.kept[from..].iter().filter_map(Line::of_field);
        let mut left = words;
        for (field, message) in refused {
            left = without_line(&left, message);
            of_fields.push(ValidationError {
                form: String::new(),
                field: field.to_string(),
                service: String::new(),
                message: message.to_string(),
            });
        }
        if !left.trim().is_empty() {
            rest.push(left);
        }
    }
    (rest, of_fields)
}

/// `text` without the first of its lines that is `words`.
fn without_line(text: &str, words: &str) -> String {
    let mut found = false;
    let rest: Vec<&str> = text
        .split('\n')
        .filter(|line| {
            let is_it = !found && line.trim() == words;
            found |= is_it;
            !is_it
        })
        .collect();
    rest.join("\n")
}

/// Whether a message of this type tells of a refusal.
pub(crate) fn is_refusal_type(kind: &str) -> bool {
    kind.eq_ignore_ascii_case("danger") || kind.eq_ignore_ascii_case("error")
}

/// The error `text` without its lines that are one of `told`; `None` when nothing else is in it. For the text that a service
/// throws with `errorsString`: it has the lines of the validation errors too, which are told beside it.
pub(crate) fn without_lines(text: String, told: &[String]) -> Option<String> {
    let is_told = |line: &str| told.iter().any(|known| known == line);
    if !text.lines().any(is_told) {
        return Some(text);
    }
    let rest: Vec<&str> = text.lines().filter(|line| !is_told(line)).collect();
    rest.iter().any(|line| !line.trim().is_empty()).then(|| rest.join("\n"))
}

/// The lines an answer's errors have so far. A service that stops on an error of a service it called throws the text of
/// all the errors held, and that text is recorded beside them: here it is told from the rows of a list that are alike,
/// and from a refusal of another field in the same words.
#[derive(Default)]
struct Lines {
    kept: Vec<Line>,
    /// Where these words are in `kept`: the first line of each field, thrown and not.
    known: HashMap<String, Vec<usize>>,
    /// The kept line that the line before this one said again.
    said_again: Option<usize>,
}

/// A line of an error, as it is told.
#[derive(Clone, Copy)]
struct Told<'a> {
    words: &'a str,
    /// The field its code names (`VALUE_INVALID[title]: ...`).
    field: Option<&'a str>,
    /// Whether a script threw it.
    thrown: bool,
}

struct Line {
    words: String,
    field: Option<String>,
    thrown: bool,
}

impl Line {
    /// The field its code named, and its words.
    fn of_field(&self) -> Option<(&str, &str)> {
        Some((self.field.as_deref()?, self.words.as_str()))
    }

    /// Whether `told` may be this line again: the same words, and not of another field. A service may leave the code out,
    /// and the field with it, when it throws a refusal on.
    fn is(&self, words: &str, told: &Told<'_>) -> bool {
        let other_field = matches!((&self.field, told.field), (Some(one), Some(other)) if one != other);
        self.words == words && !other_field
    }
}

impl Lines {
    /// Whether `told` says again what a line before it says. One of the two was thrown, or the line goes on with a thrown
    /// text of several lines, of which only the first had `Error: ` in front. A blank line never does.
    fn say_again(&mut self, told: &Told<'_>) -> bool {
        let words = told.words.trim();
        if words.is_empty() {
            return false;
        }
        let goes_on = self
            .said_again
            .map(|last| last + 1)
            .filter(|next| self.kept.get(*next).is_some_and(|line| line.is(words, told)));
        let same = || {
            let places = self.known.get(words)?;
            places.iter().copied().find(|place| {
                let line = &self.kept[*place];
                line.is(words, told) && (told.thrown || line.thrown)
            })
        };
        self.said_again = goes_on.or_else(same);
        if self.said_again.is_none() {
            let places = self.known.entry(words.to_string()).or_default();
            // the rows of a list that are alike have one place
            let alike = |place: &usize| {
                let line = &self.kept[*place];
                line.thrown == told.thrown && line.field.as_deref() == told.field
            };
            if !places.iter().any(alike) {
                places.push(self.kept.len());
            }
            self.kept.push(Line {
                words: words.to_string(),
                field: told.field.map(str::to_string),
                thrown: told.thrown,
            });
        }
        self.said_again.is_some()
    }
}

/// The codes taken off the texts of one answer.
#[derive(Default)]
pub(crate) struct Codes(Vec<String>);

impl Codes {
    /// `text` in words ([`in_words`]): several errors, or a list of errors thrown as one, each have a code of their own.
    pub(crate) fn off(&mut self, text: &str) -> String {
        self.off_error(text, &mut Lines::default()).unwrap_or_default()
    }

    /// One of the errors that have `lines` before it, in words; `None` when it only says again what they say.
    fn off_error(&mut self, text: &str, lines: &mut Lines) -> Option<String> {
        lines.said_again = None;
        let mut told = Vec::new();
        let mut repeats = false;
        for line in text.split('\n') {
            let line = self.off_line(line);
            if lines.say_again(&line) {
                repeats = true;
            } else {
                told.push(line.words);
            }
        }
        let nothing_new = repeats && told.iter().all(|line| line.trim().is_empty());
        (!nothing_new).then(|| told.join("\n"))
    }

    /// A line in words, with the field its code named and whether a script threw it.
    fn off_line<'a>(&mut self, line: &'a str) -> Told<'a> {
        let mut told = Told {
            words: line,
            field: None,
            thrown: false,
        };
        loop {
            let words = thrown_words(told.words);
            // a line with nothing after its `Error: ` stays, and one without it keeps its indent
            let was_thrown = words.len() < told.words.trim_start().len() && !words.is_empty();
            if was_thrown {
                told.thrown = true;
                told.words = words;
            }
            let Some((code, words)) = coded_line(told.words) else {
                break;
            };
            if !self.0.iter().any(|known| known == code) {
                self.0.push(code.to_string());
            }
            told.field = coded_field(told.words).or(told.field);
            told.words = words;
            // only a refusal thrown again inside another has a second code; else the words may start with a record's id
            if !told.words.starts_with("Error: ") {
                break;
            }
        }
        told
    }

    /// Put what the JSON answer `value` says of refusals in words (`errors`, `validationErrors` and the `danger` ones of
    /// `messageInfos`, also where the page's script wrote them), give the codes in `reasonCodes` and the lines of `errors` that
    /// name a field in `fieldRefusals`, when it has any.
    pub(crate) fn of_answer(mut self, value: &mut Value) {
        let Value::Map(map) = value else { return };
        let mut lines = Lines::default();
        match map.get_mut("errors") {
            Some(Value::String(text)) => *text = self.off_error(text, &mut lines).unwrap_or_default(),
            Some(Value::List(texts)) => {
                texts.retain_mut(|item| {
                    let Value::String(text) = item else { return true };
                    let words = self.off_error(text, &mut lines);
                    let told = words.is_some();
                    *text = words.unwrap_or_default();
                    told
                });
            }
            _ => {}
        }
        self.of_messages(map.get_mut("validationErrors"), |_| true);
        self.of_messages(
            map.get_mut("messageInfos"),
            |info| matches!(info.get("type"), Some(Value::String(kind)) if is_refusal_type(kind)),
        );
        let refusals = field_refusals(&lines, map.get("validationErrors"));
        if !refusals.is_empty() && !map.contains_key(FIELD_REFUSALS) {
            map.insert(FIELD_REFUSALS.to_string(), Value::List(refusals));
        }
        if !self.0.is_empty() && !map.contains_key(REASON_CODES) {
            map.insert(
                REASON_CODES.to_string(),
                Value::List(self.0.into_iter().map(Value::String).collect()),
            );
        }
    }

    fn of_messages(&mut self, list: Option<&mut Value>, refuses: impl Fn(&moqui_lib::object::ValueMap) -> bool) {
        let Some(Value::List(items)) = list else { return };
        for item in items {
            let Value::Map(item) = item else { continue };
            if !refuses(item) {
                continue;
            }
            if let Some(Value::String(text)) = item.get_mut("message") {
                *text = self.off(text);
            }
        }
    }
}

/// The `lines` whose codes named a field, as [`FIELD_REFUSALS`] has them, but for those of `validation` errors, which an answer
/// has with their fields already (a line of `errors` is its message with the names after it).
fn field_refusals(lines: &Lines, validation: Option<&Value>) -> Vec<Value> {
    let validation = match validation {
        Some(Value::List(errors)) => errors.as_slice(),
        _ => &[],
    };
    let text_of = |error: &Value, name: &str| match error {
        Value::Map(error) => error
            .get(name)
            .map(moqui_lib::object::to_plain_string)
            .unwrap_or_default(),
        _ => String::new(),
    };
    let is_told = |field: &str, words: &str| {
        let told = |error: &Value| text_of(error, "field") == field && words.starts_with(&text_of(error, "message"));
        validation.iter().any(told)
    };
    let refused = lines.kept.iter().filter_map(Line::of_field);
    refused
        .filter(|(field, words)| !is_told(field, words))
        .map(|(field, words)| {
            Value::Map(moqui_lib::object::ValueMap::from_iter([
                ("field".to_string(), Value::string(field)),
                ("message".to_string(), Value::string(words)),
            ]))
        })
        .collect()
}

#[cfg(test)]
#[path = "refusal_codes_tests.rs"]
mod tests;
