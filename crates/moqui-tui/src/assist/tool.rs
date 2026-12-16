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

//! The tools of a screen in the Assist pane (docs/ai/Assist.md "Screen tools"): the card of one, the line under its step, and
//! the words of `/back`, which takes the last call back, and `/grants`, which ends the leave to change documents without
//! asking.

use serde_json::Value;

use super::state::{list, text, Change};

/// What the card of a screen's tool says over its values: the document it asks for, who sees it, and what it would change.
pub fn card_lines(card: &Value, agent: &str) -> Vec<String> {
    let mut lines = Vec::new();
    let document = &card["document"];
    if document.is_object() {
        let title = text(document, "title");
        let for_all = document["once"] != true;
        lines.push(if for_all {
            format!("Let {agent} change {title} in this conversation?")
        } else {
            format!("Let {agent} change {title} this once?")
        });
        let readers = text(document, "readers");
        if !readers.is_empty() {
            lines.push(format!("Who sees it: {readers}"));
        }
        let outside: Vec<&str> = list(document, "outside").filter_map(Value::as_str).collect();
        if !outside.is_empty() {
            lines.push(format!("Outside: {}", outside.join(", ")));
        }
        if document["unknown"] == true {
            lines.push("Who else sees it could not be told, so each change asks.".to_string());
        }
    }
    let preview = text(&card["screenTool"], "preview");
    lines.extend(preview.lines().map(str::to_string));
    lines
}

/// A value of the card: what it changes from and to, or of a screen's tool the value alone and where it comes from.
pub fn change_line(change: &Change) -> String {
    let shown = |value: &str| {
        if value.is_empty() {
            "(empty)".to_string()
        } else {
            value.to_string()
        }
    };
    if !change.given {
        return format!(
            "{}: {} → {}",
            change.label,
            shown(&change.current),
            shown(&change.proposed)
        );
    }
    let origin = match change.origin.as_str() {
        "default" => " (default)",
        "page" => " (from the page)",
        "replaceable" => " (from the page, unless the screen sets another)",
        _ => "",
    };
    format!("{}{origin}: {}", change.label, shown(&change.proposed))
}

/// The line under the step of a decided call: that it can be taken back, or was, or what stays of one that failed.
pub fn step_line(approval: &Value) -> Option<String> {
    if approval["stays"] == true {
        return Some("It failed after its change was made, and that stays.".to_string());
    }
    match text(approval, "takeBack").as_str() {
        "open" => Some("/back takes it back".to_string()),
        "done" => Some("You took it back".to_string()),
        _ => None,
    }
}

/// What `/grants` asks: the documents, and whether to end the leave of them all.
pub fn grants_text(agent: &str, titles: &[String]) -> String {
    format!(
        "{agent} may change without asking here: {}. End that, so each asks again?",
        titles.join(", ")
    )
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    #[test]
    fn a_card_asks_for_its_document_and_says_where_each_value_comes_from() {
        let card = json!({"document": {"title": "Q3 flow", "readers": "Ana", "outside": ["Gus"], "once": false},
            "screenTool": {"preview": "Adds 1 shape"}});
        assert_eq!(
            card_lines(&card, "Assist"),
            [
                "Let Assist change Q3 flow in this conversation?",
                "Who sees it: Ana",
                "Outside: Gus",
                "Adds 1 shape"
            ]
        );
        let once = json!({"document": {"title": "Q3 flow", "once": true, "unknown": true}});
        assert_eq!(card_lines(&once, "Assist")[0], "Let Assist change Q3 flow this once?");
        assert!(card_lines(&json!({"summary": "Save"}), "Assist").is_empty());
        let change = |given: bool| Change {
            label: "id".to_string(),
            proposed: "P1".to_string(),
            origin: "page".to_string(),
            given,
            ..Change::default()
        };
        assert_eq!(change_line(&change(true)), "id (from the page): P1");
        assert_eq!(change_line(&change(false)), "id: (empty) → P1");
        assert_eq!(
            step_line(&json!({"takeBack": "open"})).as_deref(),
            Some("/back takes it back")
        );
        assert!(step_line(&json!({"status": "executed"})).is_none());
    }
}
