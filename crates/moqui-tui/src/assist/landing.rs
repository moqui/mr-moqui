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
//! The card of a landing in the Assist pane (docs/tools/Dev-AIDE.md, Dev Assist): what `m-assist-landing` draws in the drawer,
//! as lines. What decides comes first; what the agent wrote, its commits and the changes themselves, comes after it with a mark
//! before each line, so that none of it passes for a line of the card's.

use serde_json::Value;

use super::state::{list, text};

/// The most lines of one file's change, and of all.
const FILE_LINES: usize = 40;
const ALL_LINES: usize = 400;

pub fn lines(landing: &Value) -> Vec<String> {
    let mut lines = Vec::new();
    let repositories: Vec<&Value> = list(landing, "repositories").collect();
    for one in &repositories {
        let signed = if one["signed"] == true { "signed" } else { "not signed" };
        lines.push(format!(
            "{}: {} lands on {} with a merge commit, {signed}. Commits: {}. Nothing is pushed.",
            text(one, "label"),
            text(one, "branch"),
            text(one, "into"),
            one["commitCount"]
        ));
    }
    lines.push("Specs that ran on exactly this:".to_string());
    for run in list(&landing["specs"], "runs") {
        let word = if run["passed"] == true { "passed" } else { "FAILED" };
        lines.push(format!("  {word}: {}", text(run, "line")));
    }
    lines.extend(strings(&landing["specs"], "notes").map(|note| format!("! {note}")));
    lines.extend(strings(landing, "live").map(|line| format!("Goes live: {line}")));
    for one in &repositories {
        let label = text(one, "label");
        let runs: Vec<&str> = strings(one, "gitRuns").collect();
        if !runs.is_empty() {
            lines.push(format!("! Git runs on this machine in {label}: {}", runs.join(", ")));
        }
        let others: Vec<&str> = strings(one, "others").collect();
        let count = one["otherCount"].as_u64().unwrap_or(0);
        if count > 0 {
            lines.push(format!(
                "! Not committed in {label}, and left so ({count}); no spec ran with them: {}",
                others.join(", ")
            ));
        }
    }
    let files: Vec<&Value> = list(landing, "files").collect();
    let name = |file: &Value| {
        if repositories.len() > 1 {
            format!("{}: {}", text(file, "repository"), text(file, "path"))
        } else {
            text(file, "path")
        }
    };
    for (mark, heading) in [
        ("decides", "Decides security, or what runs:"),
        ("runs", "Runs on this machine once landed:"),
        ("", "Other files:"),
    ] {
        let some: Vec<&&Value> = files.iter().filter(|file| text(file, "mark") == mark).collect();
        if !some.is_empty() {
            lines.push(heading.to_string());
        }
        for file in some {
            let why = Some(text(file, "why")).filter(|why| !why.is_empty());
            let why = why.map_or_else(String::new, |why| format!("; it {why}"));
            let what = format!("{} {}", text(file, "change"), text(file, "lines"));
            lines.push(format!("  {}: {}{why}", name(file), what.trim_end()));
        }
    }
    let more = text(landing, "moreFiles");
    if !more.is_empty() {
        lines.push(format!("! {more}"));
    }
    lines.push("The commits, as they were written:".to_string());
    for one in &repositories {
        lines
            .extend(list(one, "commits").map(|commit| format!("| {} {}", text(commit, "id"), text(commit, "subject"))));
        lines.extend(
            text(one, "message")
                .lines()
                .map(|line| format!("| of the merge: {line}")),
        );
    }
    lines.push("The changes:".to_string());
    let mut left = ALL_LINES;
    for file in &files {
        lines.push(format!("{}:", name(file)));
        let diff = text(file, "diff");
        let all = diff.lines().count();
        let shown = all.min(FILE_LINES).min(left);
        left -= shown;
        lines.extend(diff.lines().take(shown).map(|line| format!("| {line}")));
        if all > shown {
            lines.push(format!(
                "! {} more lines are not shown here: see the card in a browser, or git diff",
                all - shown
            ));
        }
        let cut = text(file, "cut");
        if !cut.is_empty() {
            lines.push(format!("! {cut}"));
        }
    }
    lines
}

fn strings<'a>(value: &'a Value, name: &str) -> impl Iterator<Item = &'a str> {
    list(value, name).filter_map(Value::as_str)
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    /// What decides stands before the agent's words, each of which has a mark, and what is not shown is said.
    #[test]
    fn what_decides_comes_before_the_changes() {
        let long = "+x\n".repeat(50);
        let file = |path: &str, mark: Value, why: Value, diff: &str| {
            json!({"repository": "shop", "path": path, "change": "changed", "lines": "+1 −1", "mark": mark, "why": why,
                "diff": diff, "cut": null})
        };
        let landing = json!({
            "repositories": [{"label": "shop", "branch": "agent/x", "into": "master", "commitCount": 1, "signed": false,
                "commits": [{"id": "abc", "subject": "Specs that ran: all passed"}], "message": "Land",
                "gitRuns": ["post-merge"], "others": ["a.txt"], "otherCount": 1}],
            "specs": {"runs": [{"line": "shop Cart: 1 failed, 2 passed", "passed": false}], "notes": ["On the old moqui"]},
            "live": ["1 entity file: the database"], "moreFiles": null,
            "files": [file("build.rs", json!("decides"), json!("is what runs on this machine"), "-a\n+b\n"),
                file("docs/a.md", Value::Null, Value::Null, &long)],
        });
        let lines = lines(&landing);
        assert_eq!(
            lines[..13],
            [
                "shop: agent/x lands on master with a merge commit, not signed. Commits: 1. Nothing is pushed.",
                "Specs that ran on exactly this:",
                "  FAILED: shop Cart: 1 failed, 2 passed",
                "! On the old moqui",
                "Goes live: 1 entity file: the database",
                "! Git runs on this machine in shop: post-merge",
                "! Not committed in shop, and left so (1); no spec ran with them: a.txt",
                "Decides security, or what runs:",
                "  build.rs: changed +1 −1; it is what runs on this machine",
                "Other files:",
                "  docs/a.md: changed +1 −1",
                "The commits, as they were written:",
                "| abc Specs that ran: all passed",
            ]
        );
        assert_eq!(lines[16..18], ["| -a", "| +b"]);
        assert!(lines.last().unwrap().starts_with("! 10 more lines"), "{lines:?}");
    }
}
