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

use super::state::{list, shown, text, Change};

/// The most characters of the page's address on a card: each of its parameters has a line of its own.
const ADDRESS_MAX: usize = 200;

/// What the card of an approval says under its summary, and what it keeps under Details. Of a screen's tool first the
/// document it asks for and who sees it, then what the tool says it would change, each line marked as its words, whether the
/// page it works on is another than the one shown (`path` with `parameters`), and each value that those words may not say,
/// with where it comes from. The rest is Details: the values the server folded, and the page when it is the one shown. A
/// landing has lines of its own ([`super::landing`]). What the words do not say whole is named as the last line. Details
/// also has each long value whole, whose line above has its beginning.
pub fn card_lines(
    card: Option<&Value>,
    changes: &[Change],
    agent: &str,
    (path, parameters): (&str, &BTreeMap<String, String>),
) -> (Vec<String>, Vec<String>) {
    let Some(card) = card else {
        let (details, open): (Vec<&Change>, Vec<&Change>) = changes.iter().partition(|change| change.folded);
        let mut lines: Vec<String> = open.iter().copied().map(change_line).collect();
        lines.extend(more_line(&details));
        return (lines, detail_lines(&details, &open));
    };
    if card["landing"].is_object() {
        return (super::landing::lines(&card["landing"]), Vec::new());
    }
    let mut lines = document_lines(&card["document"], agent);
    let tool = &card["screenTool"];
    if tool["again"] == true {
        lines.push("With your edit it would change more than the values you edited, so look again.".to_string());
    }
    let preview = text(tool, "preview");
    if !preview.is_empty() {
        lines.push("What it would change, as the tool says:".to_string());
        lines.extend(preview.lines().map(|line| format!("| {line}")));
    }
    let page = &tool["page"];
    let elsewhere = page.is_object().then(|| elsewhere(page, path, parameters)).flatten();
    lines.extend(elsewhere.map(str::to_string));
    // the values of a page that is not the one shown are no news to the person only where it is
    let (details, open): (Vec<&Change>, Vec<&Change>) = changes
        .iter()
        .partition(|change| change.folded && (elsewhere.is_none() || change.origin.is_empty()));
    lines.extend(open.iter().copied().map(change_line));
    let more = more_line(&details);
    let mut details = detail_lines(&details, &open);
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
        let on = format!("On {} ({address})", text(tool, "screen"));
        if elsewhere.is_none() && !details.is_empty() {
            details.push(on);
        } else {
            lines.push(on);
        }
    }
    lines.extend(more);
    (lines, details)
}

/// The lines of Details: the values it keeps, and of the `open` ones those whose line has only their beginning. A long value
/// is whole here, each of its lines marked as its text, and beside it the value that it replaces or that replaces it.
fn detail_lines(details: &[&Change], open: &[&Change]) -> Vec<String> {
    let long = open.iter().filter(|change| change.is_long());
    let all = details.iter().chain(long).copied();
    all.flat_map(|change| {
        if !change.is_long() {
            return vec![change_line(change)];
        }
        let label = format!("{}{}", change.label, origin_words(change));
        if change.current.is_empty() {
            return whole(&label, &change.proposed);
        }
        let mut lines = whole(&format!("{label}, now"), &change.current);
        lines.extend(whole(&format!("{label}, proposed"), &change.proposed));
        lines
    })
    .collect()
}

/// A value under its name, all of it.
fn whole(name: &str, value: &str) -> Vec<String> {
    if value.is_empty() {
        return vec![format!("{name}: (empty)")];
    }
    std::iter::once(format!("{name}:"))
        .chain(value.lines().map(|line| format!("| {line}")))
        .collect()
}

/// What the fold says of the details that the lines above it do not say.
fn more_line(details: &[&Change]) -> Option<String> {
    let more: Vec<&str> = details
        .iter()
        .filter(|change| change.more)
        .map(|change| change.label.as_str())
        .collect();
    (!more.is_empty()).then(|| format!("Details, more than is said above: {}", more.join(", ")))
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

/// Where a value of the card comes from, in words; none for a change of a field.
fn origin_words(change: &Change) -> &'static str {
    if !change.given {
        return "";
    }
    match change.origin.as_str() {
        "default" => " (default)",
        "page" => " (from the page)",
        "replaceable" => " (from the page, unless the screen sets another)",
        "screen" => " (set by the screen)",
        "defaultOrScreen" => " (default, unless the screen sets another)",
        "maybeScreen" => " (not given; the screen may set it)",
        "pageOnly" => " (of the page, which the screen may go by)",
        "address" => " (from the page's address)",
        "password" => " (a password)",
        "hidden" => " (posted with it)",
        "asItWas" => " (as the page had it)",
        _ => "",
    }
}

/// A value of the card: what it changes from and to, or of a screen's tool the value alone and where it comes from.
pub fn change_line(change: &Change) -> String {
    if !change.given {
        return change.line();
    }
    format!("{}{}: {}", change.label, origin_words(change), shown(&change.proposed))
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
        let value = |label: &str, origin: &str, folded: bool| Change {
            label: label.to_string(),
            proposed: "VICTIM".to_string(),
            origin: origin.to_string(),
            given: true,
            folded,
            ..Change::default()
        };
        let values = [
            value("shapes", "", true),
            value("org", "page", true),
            value("tenantId", "screen", false),
        ];
        let (lines, details) = card_lines(Some(&card), &values, "Assist", ("/apps/board", &none));
        assert_eq!(
            lines,
            [
                "Let Assist change Q3 flow in this conversation?",
                "Who sees it: Ana",
                "Outside: Gus",
                "What it would change, as the tool says:",
                "| Adds 1 shape",
                "| Outside: nobody",
                "This is not the page you are on.",
                "org (from the page): VICTIM",
                "tenantId (set by the screen): VICTIM",
                "On Board (/apps/board?org=VICTIM)",
            ],
            "the plain words first, marked as the tool's, then what they do not say"
        );
        assert_eq!(details, ["shapes: VICTIM"]);
        let unsaid = Change {
            more: true,
            ..value("shapes", "", true)
        };
        let (lines, _) = card_lines(Some(&card), &[unsaid], "Assist", ("/apps/board", &none));
        assert_eq!(lines.last().unwrap(), "Details, more than is said above: shapes");
        let here = BTreeMap::from([("org".to_string(), "VICTIM".to_string())]);
        let (lines, details) = card_lines(Some(&card), &values, "Assist", ("/apps/board", &here));
        assert_eq!(lines.last().unwrap(), "tenantId (set by the screen): VICTIM");
        assert_eq!(
            details,
            [
                "shapes: VICTIM",
                "org (from the page): VICTIM",
                "On Board (/apps/board?org=VICTIM)"
            ]
        );
        let once = json!({"document": {"title": "Q3 flow", "once": true, "unknown": true}});
        assert_eq!(
            card_lines(Some(&once), &[], "Assist", ("", &none)).0[0],
            "Let Assist change Q3 flow this once?"
        );
        assert!(card_lines(None, &[], "Assist", ("", &none)).0.is_empty());
        // a screen's write: the change, what the address gives, and the rest under Details
        let status = Change {
            label: "Status".to_string(),
            current: "Open".to_string(),
            proposed: "Closed".to_string(),
            ..Change::default()
        };
        let kind = Change {
            more: true,
            ..value("kind", "hidden", true)
        };
        let posted = [
            status,
            value("org", "address", false),
            kind,
            value("note", "asItWas", true),
        ];
        let (lines, details) = card_lines(None, &posted, "Assist", ("", &none));
        assert_eq!(
            lines,
            [
                "Status: Open → Closed",
                "org (from the page's address): VICTIM",
                "Details, more than is said above: kind",
            ]
        );
        assert_eq!(
            details,
            ["kind (posted with it): VICTIM", "note (as the page had it): VICTIM"]
        );
        let change = |given: bool| Change {
            label: "id".to_string(),
            proposed: "P1".to_string(),
            origin: "page".to_string(),
            given,
            ..Change::default()
        };
        assert_eq!(change_line(&change(true)), "id (from the page): P1");
        // a long text has its beginning on the card and is whole in Details
        let message = Change {
            label: "message".to_string(),
            proposed: format!("Dear Ana,\n{}\nBye", "x".repeat(3_000)),
            ..Change::default()
        };
        let (lines, details) = card_lines(None, &[message], "Assist", ("", &none));
        assert_eq!(lines, ["message: (empty) → Dear Ana, (… 2 more lines, in Details)"]);
        assert_eq!(
            details,
            ["message:", "| Dear Ana,", &format!("| {}", "x".repeat(3_000)), "| Bye"]
        );
        // so has the value that a delete takes away, and one that a change replaces
        let note = |proposed: &str| Change {
            label: "note".to_string(),
            current: format!("Call first\n{}", "y".repeat(500)),
            proposed: proposed.to_string(),
            ..Change::default()
        };
        let (lines, details) = card_lines(None, &[note("")], "Assist", ("", &none));
        assert_eq!(lines, ["note: Call first (… 1 more lines, in Details) → (empty)"]);
        let now = format!("| {}", "y".repeat(500));
        assert_eq!(details, ["note, now:", "| Call first", &now, "note, proposed: (empty)"]);
        let (_, details) = card_lines(None, &[note("Knock")], "Assist", ("", &none));
        assert_eq!(
            details,
            ["note, now:", "| Call first", &now, "note, proposed:", "| Knock"]
        );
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
        let address = card_lines(Some(&long), &[], "Assist", ("/apps/board", &here)).0.pop();
        assert!(address.is_some_and(|line| line.chars().count() < ADDRESS_MAX + 20 && line.ends_with("…)")));
    }
}
