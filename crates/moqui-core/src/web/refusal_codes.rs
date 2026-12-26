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
//! a field of its own, `reasonCodes`, for the page's code or another program that acts on it.
//!
//! The services write a refusal as `CODE: words` ([`coded_line`] tells a code from a sentence). Only what is written for
//! a page is changed: `ec.message`, what a script catches, the log, a REST answer and an agent's render keep the code in
//! the text. `run_transition` marks the request as a page's ([`super::note_page_transition`]).

use moqui_lib::object::Value;

use crate::service::optional::coded_line;

/// The field of a JSON answer with the codes of its refusals, each once.
const REASON_CODES: &str = "reasonCodes";

/// `text` as a page shows it: each of its lines without the refusal code it starts with.
#[must_use]
pub fn in_words(text: &str) -> String {
    Codes::default().off(text)
}

/// Whether a message of this type tells of a refusal.
pub(crate) fn is_refusal_type(kind: &str) -> bool {
    kind.eq_ignore_ascii_case("danger") || kind.eq_ignore_ascii_case("error")
}

/// The codes taken off the texts of one answer.
#[derive(Default)]
pub(crate) struct Codes(Vec<String>);

impl Codes {
    /// `text` without the codes its lines start with: several errors, or a list of errors thrown as one, each have
    /// their own.
    pub(crate) fn off(&mut self, text: &str) -> String {
        text.split('\n')
            .map(|line| self.off_line(line))
            .collect::<Vec<_>>()
            .join("\n")
    }

    fn off_line<'a>(&mut self, line: &'a str) -> &'a str {
        let mut rest = line;
        while let Some((code, words)) = coded_line(rest) {
            if !self.0.iter().any(|known| known == code) {
                self.0.push(code.to_string());
            }
            rest = words;
            // only a refusal thrown again inside another has a second code; else the words may start with a record's id
            if !rest.starts_with("Error: ") {
                break;
            }
        }
        rest
    }

    /// Take the codes off what the JSON answer `value` says of refusals (`errors`, `validationErrors` and the `danger`
    /// ones of `messageInfos`, also where the page's script wrote them) and give them in `reasonCodes`, when it has any.
    pub(crate) fn of_answer(mut self, value: &mut Value) {
        let Value::Map(map) = value else { return };
        match map.get_mut("errors") {
            Some(Value::String(text)) => *text = self.off(text),
            Some(Value::List(texts)) => {
                for text in texts {
                    if let Value::String(text) = text {
                        *text = self.off(text);
                    }
                }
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
