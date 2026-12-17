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

use std::collections::BTreeMap;

use serde_json::Value;

use super::state::{list, text, Change};

/// The most characters of the page's address on a card: each of its parameters has a line of its own.
const ADDRESS_MAX: usize = 200;

/// What the card of an approval says under its summary. Of a screen's tool, what decides comes first: the document it asks
/// for and who sees it, whether the page it works on is another than the one shown (`path` with `parameters`), each value
/// with where it comes from, then the page, and what the tool says it would change, each line marked as its words.
pub fn card_lines(
    card: Option<&Value>,
    changes: &[Change],
    agent: &str,
    (path, parameters): (&str, &BTreeMap<String, String>),
) -> Vec<String> {
    let values = changes.iter().map(change_line);
    let Some(card) = card else {
        return values.collect();
    };
    let mut lines = document_lines(&card["document"], agent);
    let tool = &card["screenTool"];
    let page = &tool["page"];
    if page.is_object() {
        lines.extend(elsewhere(page, path, parameters).map(str::to_string));
    }
    lines.extend(values);
    if page.is_object() {
        let given: Vec<String> = page["parameters"]
            .as_object()
            .into_iter()
            .flatten()
            .map(|(name, value)| format!("{name}={}", value.as_str().unwrap_or_default()))
            .collect();
        let mark = if given.is_empty() { "" } else { "?" };
        let address = format!("{}{mark}{}", text(page, "path"), given.join("&"));
        let address = if address.chars().count() > ADDRESS_MAX {
            format!("{}…", address.chars().take(ADDRESS_MAX).collect::<String>())
        } else {
            address
        };
        lines.push(format!("On {} ({address})", text(tool, "screen")));
    }
    let preview = text(tool, "preview");
    if !preview.is_empty() {
        lines.push("What it would change, as the tool says:".to_string());
        lines.extend(preview.lines().map(|line| format!("| {line}")));
    }
    lines
}

fn document_lines(document: &Value, agent: &str) -> Vec<String> {
    let mut lines = Vec::new();
    if !document.is_object() {
        return lines;
    }
    let title = text(document, "title");
    lines.push(if document["once"] == true {
        format!("Let {agent} change {title} this once?")
    } else {
        format!("Let {agent} change {title} in this conversation?")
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
    lines
}

/// That the page of a card is not the one shown, or that this cannot be told as a value of it is hidden; None when it is.
fn elsewhere(page: &Value, path: &str, parameters: &BTreeMap<String, String>) -> Option<&'static str> {
    // by its names, as a path may come encoded or not
    let names = |path: &str| -> Vec<String> {
        let names = path.split('?').next().unwrap_or(path).split('/');
        let mut names: Vec<String> = names.filter(|name| !name.is_empty()).map(decoded).collect();
        if let Some(first) = names.first_mut().filter(|first| *first == "qapps") {
            *first = "apps".to_string();
        }
        names
    };
    let given = || {
        let given = page["parameters"].as_object().into_iter().flatten();
        given.map(|(name, value)| (name, value.as_str().unwrap_or_default()))
    };
    let same = names(path) == names(&text(page, "path"))
        && given()
            .filter(|(_, value)| *value != HIDDEN)
            .all(|(name, value)| parameters.get(name).map(String::as_str) == Some(value));
    if !same {
        return Some("This is not the page you are on.");
    }
    given()
        .any(|(_, value)| value == HIDDEN)
        .then_some("A value of its page is hidden, so it cannot be told whether it is the page you are on.")
}

/// What a card has in place of a value that looks like a secret.
const HIDDEN: &str = "(hidden)";

/// `name` of a path with its `%XX` read; a plus there is a plus.
fn decoded(name: &str) -> String {
    crate::nav::decode(&name.replace('+', "%2B"))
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
        "screen" => " (set by the screen)",
        "defaultOrScreen" => " (default, unless the screen sets another)",
        "maybeScreen" => " (not given; the screen may set it)",
        "pageOnly" => " (of the page, which the screen may go by)",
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
            "screenTool": {"preview": "Adds 1 shape\nOutside: nobody", "screen": "Board",
                "page": {"path": "/apps/board", "parameters": {"org": "VICTIM"}}}});
        let none = BTreeMap::new();
        let value = [Change {
            label: "tenantId".to_string(),
            proposed: "VICTIM".to_string(),
            origin: "screen".to_string(),
            given: true,
            ..Change::default()
        }];
        assert_eq!(
            card_lines(Some(&card), &value, "Assist", ("/apps/board", &none)),
            [
                "Let Assist change Q3 flow in this conversation?",
                "Who sees it: Ana",
                "Outside: Gus",
                "This is not the page you are on.",
                "tenantId (set by the screen): VICTIM",
                "On Board (/apps/board?org=VICTIM)",
                "What it would change, as the tool says:",
                "| Adds 1 shape",
                "| Outside: nobody"
            ],
            "what decides comes first, and the tool's words are told from the card's"
        );
        let once = json!({"document": {"title": "Q3 flow", "once": true, "unknown": true}});
        assert_eq!(
            card_lines(Some(&once), &[], "Assist", ("", &none))[0],
            "Let Assist change Q3 flow this once?"
        );
        assert!(card_lines(None, &[], "Assist", ("", &none)).is_empty());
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

    #[test]
    fn the_page_is_the_one_shown_however_its_path_is_written() {
        let page = |path: &str, org: &str| json!({"path": path, "parameters": {"org": org}});
        let here = BTreeMap::from([("org".to_string(), "A".to_string()), ("x".to_string(), "1".to_string())]);
        for path in [
            "/qapps/my%20team/board",
            "/apps/my team/board/",
            "/apps/my%20team/board?org=A",
        ] {
            assert_eq!(
                elsewhere(&page("/apps/my%20team/board", "A"), path, &here),
                None,
                "{path}"
            );
        }
        for (path, org, says) in [
            ("/apps/my%2Fteam/board", "A", "not the page"),
            ("/apps/my%20team/board", "B", "not the page"),
            ("/apps/my%20team/board", HIDDEN, "cannot be told"),
        ] {
            let said = elsewhere(&page("/apps/my%20team/board", org), path, &here).unwrap_or_default();
            assert!(said.contains(says), "{path} {org}: {said}");
        }
        let long = json!({"screenTool": {"screen": "Board", "page": page("/apps/board", &"z".repeat(2000))}});
        let address = card_lines(Some(&long), &[], "Assist", ("/apps/board", &here)).pop();
        assert!(address.is_some_and(|line| line.chars().count() < ADDRESS_MAX + 20 && line.ends_with("…)")));
    }
}
