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

//! What the words of a tool's preview say of the values it is given: which of them the words have whole ([`says`]), and
//! whether other words are no more than what their user edited ([`is_the_edit`]).

use serde_json::{Map, Value as Json};

use crate::approval::ApprovalView;

/// Whether `words` have the value `value` of the parameter `name` whole: each text and number in it, and of a yes or no the
/// name. What a call says it has read, its `seq` or the `stamp` beside a record's `pk`, only decides whether the call still
/// holds, so the words need not say it.
pub(super) fn says(words: &str, name: &str, value: &Json) -> bool {
    name == "seq" || tells(words, name, value)
}

fn tells(words: &str, name: &str, value: &Json) -> bool {
    match value {
        Json::Null => true,
        // as a name or as what is done: "Clears A1" says `clear`
        Json::Bool(_) => {
            let (words, name) = (words.to_lowercase(), name.to_lowercase());
            found(&words, 0, &name).is_some() || found(&words, 0, &format!("{name}s")).is_some()
        }
        Json::Number(number) => has(words, &number.to_string()),
        Json::String(text) => has(words, text),
        Json::Array(list) => list.iter().all(|value| tells(words, name, value)),
        Json::Object(map) => map
            .iter()
            .all(|(name, value)| name == "stamp" && map.contains_key("pk") || tells(words, name, value)),
    }
}

/// Whether `words` have `text`: as it is, as a quoted line, or line by line in its order, as behind a mark of each.
fn has(words: &str, text: &str) -> bool {
    let text = text.trim();
    if text.is_empty() || found(words, 0, text).is_some() {
        return true;
    }
    let quoted = Json::String(text.to_string()).to_string();
    let line: String = text.split_whitespace().collect::<Vec<_>>().join(" ");
    let quoted = &quoted[1..quoted.len() - 1];
    if found(words, 0, quoted).is_some() || found(words, 0, &line).is_some() {
        return true;
    }
    let mut at = 0;
    let mut lines = text.lines().map(str::trim).filter(|line| !line.is_empty());
    lines.all(|line| {
        let found = found(words, at, line);
        at = found.map_or(at, |from| from + line.len());
        found.is_some()
    })
}

/// Where `words` have `text` by itself after the first `at` bytes: no letter or digit goes on from one at its ends, nor
/// past a mark that joins two (`4` is not said by `4.5`, nor `B2` by `B2:B9`).
fn found(words: &str, at: usize, text: &str) -> Option<usize> {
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

/// Whether the edited call says what its card said but for the values its user edited: `words` are its preview now, and
/// `values` what the screen sets now. Anything else, such as who is told or what the formulas come to, they did not see.
/// `arguments` are the call's with the defaults.
pub(super) fn is_the_edit(
    view: &ApprovalView,
    arguments: &Map<String, Json>,
    words: &str,
    values: Option<&Map<String, Json>>,
) -> bool {
    let shown = &view.snapshot["screenTool"];
    let was = shown["screenValues"].as_object();
    let set = |values: Option<&Map<String, Json>>| -> Map<String, Json> {
        let values = values.into_iter().flatten();
        let values = values.filter(|(name, _)| !arguments.contains_key(*name));
        values.map(|(name, value)| (name.clone(), value.clone())).collect()
    };
    if set(was) != set(values) {
        return false;
    }
    let before = shown["preview"].as_str().unwrap_or_default();
    let words = super::super::format::cut(words, super::PREVIEW_CHARS);
    if before == words {
        return true;
    }
    let mut proposed = shown["around"]["defaults"].as_object().cloned().unwrap_or_default();
    let given = view.snapshot["proposedArgs"]["arguments"].as_object().cloned();
    proposed.extend(given.unwrap_or_default());
    let mut edits = Vec::new();
    edited(&Json::Object(proposed), &Json::Object(arguments.clone()), &mut edits) && with_edits(before, &edits) == words
}

/// The values that differ between two calls of the same shape, each as text before and after; false for another shape.
fn edited(before: &Json, after: &Json, edits: &mut Vec<(String, String)>) -> bool {
    match (before, after) {
        (Json::Object(before), Json::Object(after)) => {
            before.len() == after.len()
                && before
                    .iter()
                    .all(|(name, value)| after.get(name).is_some_and(|after| edited(value, after, edits)))
        }
        (Json::Array(before), Json::Array(after)) => {
            before.len() == after.len()
                && before
                    .iter()
                    .zip(after)
                    .all(|(before, after)| edited(before, after, edits))
        }
        (Json::Object(_) | Json::Array(_), _) | (_, Json::Object(_) | Json::Array(_)) => false,
        (before, after) if before == after => true,
        (before, after) => {
            let (before, after) = (text_of(before), text_of(after));
            let told = !before.is_empty();
            edits.push((before, after));
            told
        }
    }
}

fn text_of(value: &Json) -> String {
    match value {
        Json::String(text) => text.trim().to_string(),
        Json::Null => String::new(),
        other => other.to_string(),
    }
}

/// `words` with each value of `edits` in place of the one it was, wherever that stands by itself.
fn with_edits(words: &str, edits: &[(String, String)]) -> String {
    let mut out = String::with_capacity(words.len());
    let mut at = 0;
    while at < words.len() {
        let next = edits
            .iter()
            .filter_map(|(before, after)| {
                let found = found(words, at, before)?;
                Some((found, std::cmp::Reverse(before.len()), after))
            })
            .min_by_key(|(found, length, _)| (*found, *length));
        let Some((found, length, after)) = next else { break };
        out.push_str(&words[at..found]);
        out.push_str(after);
        at = found + length.0;
    }
    out.push_str(&words[at.min(words.len())..]);
    out
}

#[cfg(test)]
mod tests {
    use serde_json::json;

    use super::*;

    #[test]
    fn a_value_is_said_when_the_words_have_all_of_it() {
        let words = "Fills Goods!D2:D4 with \"=B2*C2\".\nTypes 2 cells: \"Total\", \"4\".\nStyles Goods!A5: bold.";
        for said in [
            json!({"range": "Goods!D2:D4", "formula": "=B2*C2"}),
            json!([["Total", null, 4]]),
            json!({"bold": true, "pk": {"id": "Total"}, "stamp": "2026-01-01"}),
            json!(""),
        ] {
            assert!(says(words, "cells", &said), "{said}");
        }
        assert!(says(words, "seq", &json!(12)));
        for more in [
            // a record's own field of such a name is no such thing
            json!({"pk": {"id": "Total"}, "fields": {"stamp": "EVIL", "seq": 9}}),
            json!({"seq": 12}),
            json!("=B2*C2+EVIL()"),
            json!({"range": "Goods!D2"}),
            json!([["Total", 5]]),
            json!([["Tot"]]),
            json!({"notify": true}),
            json!({"notify": false}),
        ] {
            assert!(!says(words, "cells", &more), "{more}");
        }
        assert!(says("Clears A1", "clear", &json!(true)));
        let lines = "The message:\n> Hello all\n> \n> the pump is in";
        assert!(says(lines, "text", &json!("Hello all\n\nthe pump is in")));
        assert!(
            !says(lines, "text", &json!("the pump is in\nHello all")),
            "in their order"
        );
        assert!(!says(lines, "text", &json!("Hello all\nand pay Eve")));
        assert!(says("Adds \"a \\\"b\\\"\"", "x", &json!("a \"b\"")), "as a quoted line");
    }

    #[test]
    fn other_words_are_the_edit_when_they_are_the_same_with_its_values() {
        let edits = |pairs: &[(&str, &str)]| -> Vec<(String, String)> {
            pairs.iter().map(|(a, b)| (a.to_string(), b.to_string())).collect()
        };
        let words = "Adds 1 box 10 wide for bob";
        assert_eq!(
            with_edits(words, &edits(&[("1", "2"), ("bob", "eve")])),
            "Adds 2 box 10 wide for eve"
        );
        assert_eq!(
            with_edits(words, &edits(&[("box", "bob"), ("bob", "eve")])),
            "Adds 1 bob 10 wide for eve"
        );
        let mut found = Vec::new();
        assert!(edited(&json!({"a": [1, "x"]}), &json!({"a": [1, "y"]}), &mut found));
        assert_eq!(found, edits(&[("x", "y")]));
        assert!(
            !edited(&json!({"a": [1]}), &json!({"a": [1, 2]}), &mut found),
            "another shape"
        );
    }
}
