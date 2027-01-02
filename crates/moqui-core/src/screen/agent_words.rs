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

//! What the `preview` of an agent's tool says ([`Words`]): its text, and which values of the call that text tells in full. The
//! card of a call keeps its values closed under its words, and says so of one that they do not tell whole.

use serde_json::Value as Json;

use moqui_lib::object::Value;

/// What a preview answered: a text, or `{words, tells}` with the text and the names of the parameters that it tells in full
/// in this call, in words of its own (a record by its title, a time by the day it is).
#[derive(Clone, Debug, Default, PartialEq)]
pub struct Words {
    /// Empty when it says nothing.
    pub text: String,
    pub tells: Vec<String>,
}

impl Words {
    /// The words of the `value` a preview answered; None for one that is no text and has no `words`.
    #[must_use]
    pub fn of(value: &Value) -> Option<Self> {
        let text = |value: &Value| match value {
            Value::String(text) => Some(text.trim().to_string()),
            _ => None,
        };
        match value {
            Value::Map(map) => Some(Self {
                text: text(map.get("words")?)?,
                tells: match map.get("tells") {
                    Some(Value::List(names)) => names.iter().filter_map(text).collect(),
                    _ => Vec::new(),
                },
            }),
            other => text(other).map(|text| Self {
                text,
                tells: Vec::new(),
            }),
        }
    }

    /// Whether the words tell the `value` of the parameter `name` in full: the preview says that they do, or they have each
    /// text and number in it, and the name of a yes or no within it. A parameter that is itself a yes or no is told only
    /// where the preview says so: its name among the words does not say which of the two it is.
    #[must_use]
    pub fn tell(&self, name: &str, value: &Json) -> bool {
        self.tells.iter().any(|told| told == name) || (!value.is_boolean() && has_all(&self.text, name, value))
    }
}

fn has_all(words: &str, name: &str, value: &Json) -> bool {
    match value {
        Json::Null => true,
        Json::Bool(_) => find(&words.to_lowercase(), 0, &name.to_lowercase()).is_some(),
        Json::Number(number) => has(words, &number.to_string()),
        Json::String(text) => has(words, text),
        Json::Array(list) => list.iter().all(|value| has_all(words, name, value)),
        Json::Object(map) => map.iter().all(|(name, value)| has_all(words, name, value)),
    }
}

/// Whether `words` have `text`: as it is, as a quoted line, or line by line in its order, as behind a mark of each.
fn has(words: &str, text: &str) -> bool {
    let text = text.trim();
    if text.is_empty() || find(words, 0, text).is_some() {
        return true;
    }
    let quoted = Json::String(text.to_string()).to_string();
    let line: String = text.split_whitespace().collect::<Vec<_>>().join(" ");
    let quoted = &quoted[1..quoted.len() - 1];
    if find(words, 0, quoted).is_some() || find(words, 0, &line).is_some() {
        return true;
    }
    let mut at = 0;
    let mut lines = text.lines().map(str::trim).filter(|line| !line.is_empty());
    lines.all(|line| {
        let found = find(words, at, line);
        at = found.map_or(at, |from| from + line.len());
        found.is_some()
    })
}

/// Where `words` have `text` by itself after the first `at` bytes: no letter or digit goes on from one at its ends, nor
/// past a mark that joins two (`4` is not said by `4.5`, nor `B2` by `B2:B9`).
#[must_use]
pub fn find(words: &str, at: usize, text: &str) -> Option<usize> {
    let goes_on = |away: &mut dyn Iterator<Item = char>| {
        let next = away.next();
        next.is_some_and(char::is_alphanumeric)
            || next.is_some_and(|mark| ".,:_/-".contains(mark)) && away.next().is_some_and(char::is_alphanumeric)
    };
    let (first, last) = (text.chars().next()?, text.chars().next_back()?);
    let mut from = at;
    loop {
        let next = from + words[from..].find(text)?;
        let (before, after) = (&words[..next], &words[next + text.len()..]);
        let joined = first.is_alphanumeric() && goes_on(&mut before.chars().rev())
            || last.is_alphanumeric() && goes_on(&mut after.chars());
        if !joined {
            return Some(next);
        }
        from = next + first.len_utf8();
    }
}

#[cfg(test)]
mod tests {
    use serde_json::json;

    use super::*;

    #[test]
    fn a_value_is_told_when_the_words_have_all_of_it() {
        let words = "Fills Goods!D2:D4 with \"=B2*C2\".\nTypes 2 cells: \"Total\", \"4\".\nStyles Goods!A5: bold.";
        for told in [
            json!({"range": "Goods!D2:D4", "formula": "=B2*C2"}),
            json!([["Total", null, 4]]),
            json!({"bold": true}),
            json!(""),
        ] {
            assert!(has_all(words, "cells", &told), "{told}");
        }
        for more in [
            json!("=B2*C2+EVIL()"),
            json!({"range": "Goods!D2"}),
            json!([["Total", 5]]),
            json!([["Tot"]]),
            json!({"notify": true}),
            json!({"notify": false}),
            json!({"seq": 12}),
        ] {
            assert!(!has_all(words, "cells", &more), "{more}");
        }
        let lines = "The message:\n> Hello all\n> \n> the pump is in";
        assert!(has_all(lines, "text", &json!("Hello all\n\nthe pump is in")));
        assert!(
            !has_all(lines, "text", &json!("the pump is in\nHello all")),
            "in their order"
        );
        assert!(!has_all(lines, "text", &json!("Hello all\nand pay Eve")));
        assert!(
            has_all("Adds \"a \\\"b\\\"\"", "x", &json!("a \"b\"")),
            "as a quoted line"
        );
    }

    #[test]
    fn a_preview_names_what_its_words_tell_in_their_own_way() {
        let answer = |json: Json| Words::of(&moqui_lib::json::from_json(&json));
        let words = answer(json!({"words": " Moves the event \"Lunch\" ", "tells": ["eventId"]})).unwrap();
        assert_eq!(words.text, "Moves the event \"Lunch\"");
        assert!(words.tell("eventId", &json!("100123")));
        assert!(!words.tell("start", &json!("2026-12-17 12:00")));
        assert!(!answer(json!("Moves it")).unwrap().tell("eventId", &json!("100123")));
        // a yes or no of its own is told where the preview names it
        let words = answer(json!({"words": "Moves it and will notify all", "tells": ["notify"]})).unwrap();
        assert!(words.tell("notify", &json!(true)));
        assert!(!answer(json!("Moves it and will notify all"))
            .unwrap()
            .tell("notify", &json!(true)));
        assert_eq!(answer(json!("  ")), Some(Words::default()));
        assert_eq!(answer(json!({"count": 2})), None);
        assert_eq!(answer(Json::Null), None);
    }
}
