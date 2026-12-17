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

//! Whether the words of a tool's preview are no more than what its user edited ([`is_the_edit`]).

use moqui_core::screen::agent_words::find;
use serde_json::{Map, Value as Json};

use crate::approval::ApprovalView;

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
                let found = find(words, at, before)?;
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
