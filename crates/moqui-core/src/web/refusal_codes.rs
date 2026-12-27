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
//! throw comes off too, and a refusal that was thrown on through several services is told once.
//!
//! The services write a refusal as `CODE: words` ([`coded_line`] tells a code from a sentence). Only what is written for
//! a page is changed: `ec.message`, what a script catches, the log, a REST answer and an agent's render keep the text as
//! it is. `run_transition` marks the request as a page's ([`super::note_page_transition`]).

use std::collections::HashMap;

use moqui_lib::object::Value;

use crate::service::optional::{coded_line, thrown_words};

/// The field of a JSON answer with the codes of its refusals, each once.
const REASON_CODES: &str = "reasonCodes";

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

/// Whether a message of this type tells of a refusal.
pub(crate) fn is_refusal_type(kind: &str) -> bool {
    kind.eq_ignore_ascii_case("danger") || kind.eq_ignore_ascii_case("error")
}

/// The lines an answer's errors have so far. A service that stops on an error of a service it called throws the text of
/// all the errors held, and that text is recorded beside them: here it is told from the rows of a list that are alike.
#[derive(Default)]
struct Lines {
    kept: Vec<String>,
    /// Where each of them was first, and whether a script threw one of that text.
    known: HashMap<String, (usize, bool)>,
    /// The kept line that the line before this one said again.
    said_again: Option<usize>,
}

impl Lines {
    /// Whether `words` say again what a line before them says. One of the two was thrown, or the line goes on with a
    /// thrown text of several lines, of which only the first had `Error: ` in front. A blank line never does.
    fn say_again(&mut self, words: &str, thrown: bool) -> bool {
        let words = words.trim();
        if words.is_empty() {
            return false;
        }
        let goes_on = self
            .said_again
            .map(|last| last + 1)
            .filter(|next| self.kept.get(*next).is_some_and(|line| line == words));
        let same = self
            .known
            .get(words)
            .and_then(|(first, before)| (thrown || *before).then_some(*first));
        self.said_again = goes_on.or(same);
        if self.said_again.is_none() {
            let place = self.known.entry(words.to_string()).or_insert((self.kept.len(), thrown));
            place.1 |= thrown;
            self.kept.push(words.to_string());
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
            let (words, thrown) = self.off_line(line);
            if lines.say_again(words, thrown) {
                repeats = true;
            } else {
                told.push(words);
            }
        }
        let nothing_new = repeats && told.iter().all(|line| line.trim().is_empty());
        (!nothing_new).then(|| told.join("\n"))
    }

    /// The words of a line, and whether a script threw it.
    fn off_line<'a>(&mut self, line: &'a str) -> (&'a str, bool) {
        let mut rest = line;
        let mut thrown = false;
        loop {
            let words = thrown_words(rest);
            // a line with nothing after its `Error: ` stays, and one without it keeps its indent
            let was_thrown = words.len() < rest.trim_start().len() && !words.is_empty();
            if was_thrown {
                thrown = true;
                rest = words;
            }
            let Some((code, words)) = coded_line(rest) else { break };
            if !self.0.iter().any(|known| known == code) {
                self.0.push(code.to_string());
            }
            rest = words;
            // only a refusal thrown again inside another has a second code; else the words may start with a record's id
            if !rest.starts_with("Error: ") {
                break;
            }
        }
        (rest, thrown)
    }

    /// Put what the JSON answer `value` says of refusals in words (`errors`, `validationErrors` and the `danger` ones of
    /// `messageInfos`, also where the page's script wrote them) and give the codes in `reasonCodes`, when it has any.
    pub(crate) fn of_answer(mut self, value: &mut Value) {
        let Value::Map(map) = value else { return };
        match map.get_mut("errors") {
            Some(Value::String(text)) => *text = self.off(text),
            Some(Value::List(texts)) => {
                let mut lines = Lines::default();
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

#[cfg(test)]
#[path = "refusal_codes_tests.rs"]
mod tests;
